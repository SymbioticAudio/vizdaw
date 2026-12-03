# Host Track H6: Packaging and the 27.1.0 Release Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** One command on each platform makes the 27.1.0 package, with every licence notice in it, and CI makes both packages without secrets.

**Architecture:** One notices script covers the GPUI build for a given target. `scripts/make-gpui-app.sh package` makes `dist/VizDAW.app`, and `scripts/package-linux.sh` makes a `.deb` from a plain `usr/` tree. `scripts/package-release.sh` calls the right one, signs if it can, and prints the checksum. A release workflow runs the same scripts. Nothing publishes: that is the owner's step.

**Tech Stack:** bash, Python 3 (the notices script), `dpkg-deb`, `codesign` and `notarytool`, GitHub Actions. No new crate.

**Spec:** `docs/superpowers/specs/2026-11-20-cross-platform-27-1-design.md` §5, §9 phase 5, §10, §11. Backlog rows: "Third-party notices for the GPUI build", "Icon licence in packaging", "Brand glyphs in release and Linux packaging", "Installing the Linux desktop entry", "Sign VizDAW and vizdaw-mcp with Developer ID, notarize", "Release-gate review leftovers: licence notices".

**Order:** last of the three. Tasks 1 and 2 can start any time. Task 4 needs H5's outputs to be complete (it can be written before with them required by a flag). The version bump (Task 6) and the release itself wait for H3, H4, H5, 10r and 10t.

## The Linux package, compared

| | `.deb` | AppImage | Flatpak |
|---|---|---|---|
| Plug-in folders (`~/.clap`, `/usr/lib/clap`, `~/.vst3`, …) | As any program | As any program, but libraries it bundles can clash with a plug-in's | `/usr` is a reserved path, host folders appear under `/run/host` ([permissions](https://docs.flatpak.org/en/latest/sandbox-permissions.html)), and users report that host plug-ins can't be used ([thread](https://discussion.fedoraproject.org/t/88280)) |
| PipeWire and ALSA MIDI (H3) | Direct | Direct | Needs sockets and `--device=all` |
| Editors under XWayland | Direct | Direct | X11 access needed; the plug-in's own libraries may be missing |
| A fixed path for `vizdaw-mcp` (users copy it into an agent host) and for the bundled EQ in the plug-in catalogue | `/usr/bin`, `/usr/lib/vizdaw` | No: it runs from a mount point that isn't the AppImage's own path (`APPDIR`, [docs](https://docs.appimage.org/packaging-guide/environment-variables.html)), by default a new one at each launch | No: inside the sandbox |
| Desktop entry, MIME types, icon | Installed and registered by dpkg's triggers | By hand or with another tool | Exported |
| Runs on | Debian and Ubuntu family, from the build's glibc up | Most distributions, same glibc floor; some versions need FUSE 2 ([FUSE](https://github.com/AppImage/AppImageKit/wiki/FUSE)) | All with Flatpak |

**Chosen: `.deb`, x86_64.** The owner's desktop and the CI are Ubuntu, everything a DAW needs works without exceptions, and two VizDAW features need a fixed path. Other distributions build from source at 27.1.0, and the tree under `dist/linux/` can be copied to `/usr/local`, because the app finds its files relative to its own `bin`. *If wrong:* an AppImage or a tarball can be made from the same tree later, after `vizdaw-mcp`'s path is solved.

## Rulings

1. **Build the released `.deb` in an `ubuntu:24.04` container** (glibc 2.39), never on the box's own Ubuntu 26.04, or it runs only there and newer. `ubuntu-latest` was due to move to 26.04 by November 2026 ([GitHub](https://github.blog/changelog/2026-09-17-ubuntu-26-generally-available-and-latest-migration)) and the 22.04 runner image ends in April 2027, so the container is named, not the runner. The box uses the same image through `podman`. *If wrong* (an older distribution matters): `ubuntu:22.04` in one place, if GPUI's libraries allow it.
2. **The official packages are made by hand, not by CI.** CI has no secrets and can't have the owner's glyphs (the design repo's artwork is all rights reserved). CI makes both packages with the standard icons to prove the scripts. The official ones are made by the controller: macOS on the Mac mini, Linux on the box, both with `VIZDAW_REQUIRE_BRAND=1`. *If wrong:* the owner adds a read-only deploy key and the workflow gets one step.
3. **The Mac keeps the `screenshot` feature in the release,** because Co-Producer's screenshots need it. It switches on GPUI's `test-support`, as in every build tested so far. Linux doesn't need it (X11 reads the window), so the Linux package is built without.
4. **Ad hoc signing is the fallback, never a failure.** Without `VIZDAW_SIGN_ID`, `package-release.sh` signs ad hoc and prints: `NOT NOTARIZED: no Developer ID (VIZDAW_SIGN_ID is not set). macOS will ask people to allow VizDAW in System Settings › Privacy & Security.`
5. **The bundle is `org.vizdaw.VizDAW`, "VizDAW"** in the package; the dev build stays `org.vizdaw.gpui.dev`. macOS asks for the microphone once more.
6. **An "About VizDAW" item** above "Licences…": an alert, "VizDAW 27.1.0" and the two licence lines. macOS showed one in the retired app; GPUI has none, and the version must be readable somewhere. Also `vizdaw-gpui --version`.
7. **Text that says "in 26.0.0" says "in this version".** The song format number (12) is separate and doesn't change; nothing in a song names the app version. DAWproject, AAF, the plug-in host name and MCP read `CARGO_PKG_VERSION` already.
8. **Fonts in the binary.** GPUI compiles in font files (`assets/fonts/lilex` and `assets/fonts/ibm-plex-sans` at the pin), under the SIL Open Font License 1.1. Their texts go into the notices. The OFL FAQ calls fonts in a package "mere aggregation", which the licence allows ([FAQ](https://ctan.math.washington.edu/tex-archive/fonts/gentium-sil/GentiumBook/OFL-FAQ.txt)). Shipping them this way is the default; the owner is told. *If wrong:* a GPUI patch that drops the fonts.
9. **`dpkg` needs a maintainer address.** Default: `VizDAW project <noreply@vizdaw.invalid>`. Never the owner's address without asking.

10. **The glyph's SVG isn't shipped as a file.** The Mac's icon is a set of pictures too. Without the brand there is no icon file, and the desktop shows its generic one. **Open for the owner:** `LICENSE`'s section 7 permission names the "SymbioticBrand library", the Swift package the retired app linked. The GPUI build compiles in glyph files instead. Default: read it as covering them and change nothing. *If wrong:* the owner rewords `LICENSE` before the official packages go out; standard-icon packages aren't affected.

## Global Constraints

- **`LICENSE` is never edited** (no task touches it), and neither is the artwork rule: glyph files stay under `target/`, and `git status` is clean after every script.
- **Allowed licences** of everything shipped: MIT, MIT-0, Apache-2.0 (also with the LLVM exception), BSD-2/3, 0BSD, ISC, Zlib, BSL-1.0, Unlicense, CC0-1.0, Unicode-3.0, MPL-2.0, LGPL-2.1 and later, GPL-3.0, AGPL-3.0 (JUCE, in Multi-Q), OFL-1.1 (fonts). Anything else stops the build.
- **No secrets** in the repo, the workflow or the logs. The workflow has `permissions: contents: read`, and never publishes, tags or signs.
- **No brand names** in UI or repo text; licence notices, package names that `dpkg` needs, and existing file names are exempt. "Apple" only for platform facts. The UI says "track".
- **Scripts:** `set -euo pipefail`; they run on macOS's bash 3.2 where they are for the Mac; quote every path (the repo may have spaces above it).
- **Every cargo command,** and every script that runs cargo, goes under the process-group alarm, in the foreground, with `export PATH="$HOME/.cargo/bin:$PATH"`:
  ```
  CARGO_BUILD_JOBS=4 perl -e '$t=shift;$p=fork;if(!$p){setpgrp(0,0);exec @ARGV}$SIG{ALRM}=sub{kill 9,-$p;exit 142};alarm $t;waitpid($p,0);exit($?>>8)' 3000 cargo test -p core-control
  ```
  A release build may use 5400. 142 is a hang to diagnose.
- **Before every commit:** `cargo fmt --all -- --check`, `cargo clippy --workspace --all-targets -- -D warnings`, the task's tests, and `bash -n` on each changed script.
- **Safety:** never install a package on the owner's Mac or the box, or register a desktop entry there, from a task: installs happen in a throwaway container. Never launch the app against a real home. No GUI tools. Don't push, tag or publish.
- **Review pace (owner):** crashes, data loss, wrong overwrites or results; here also a missing licence text or a leaked glyph.
- **Commit trailers:**
  ```
  Co-Authored-By: Claude Opus 5.5 <noreply@anthropic.com>
  Claude-Session: https://claude.ai/code/session_01QPzFTS3DgR5v1Njo5p5jh7
  ```

## What each task needs

| Task | Where | Can start now |
|---|---|---|
| 1 Notices for both platforms | Mac or box (both targets' crates fetched) | Yes |
| 2 The Mac package | Mac | Yes |
| 3 Signing and notarizing | Mac; a person with a Developer ID for the real run | After 2 |
| 4 The Linux package | Box, or CI | After 1; complete only after H5 |
| 5 The release workflow | CI | After 2 and 4 |
| 6 Version 27.1.0, About | Mac or box | Last, after the other slices merge |
| 7 Docs and the release list | Any | With 6 |

Box packages (Ubuntu 26.04): `sudo apt-get install -y dpkg-dev desktop-file-utils shared-mime-info libxml2-utils librsvg2-bin podman xvfb`, beside H5's list and what H3 asks for (`libclang-dev`, `libpipewire-0.3-dev`, `libasound2-dev`).

**Shared files:** `.github/workflows/ci.yml` (H3, H4, H5), `menus.rs` (10t, 10r), `scripts/third-party-notices.sh` and `scripts/make-gpui-app.sh` (10s is merged; nobody else now), `Cargo.lock`, the docs. H6 merges after all of them.

## Review Focus

1. **A crate with no licence text, or a licence not on the list,** must stop the build, not print a blank. Task 1.
2. **A build without the glyphs passed off as official, or glyph files left in the package tree or the repo.** Tasks 2 and 4.
3. **An install on a clean machine that lacks a library the app loads at run time** (Vulkan, xkbcommon, Wayland): a declared dependency, not a crash. Task 4.
4. **A package upgrade or removal** never touches `~/.local/share/vizdaw` or songs. Task 4.
5. **A signed app that can't load the user's plug-ins or the microphone,** because the hardened runtime forbids it. Task 3.

## File Structure

| File | Responsibility |
|---|---|
| `scripts/third-party-notices.sh` | the notices of the GPUI build, for one target |
| `scripts/brand-env.sh` (new) | the brand block both packagers source |
| `scripts/make-gpui-app.sh` | `debug`, `release` and the new `package` |
| `scripts/sign-macos.sh`, `packaging/macos/entitlements.plist` (new) | signing and notarizing |
| `scripts/package-linux.sh`, `packaging/linux/{build-deps.sh,Containerfile}` (new) | the tree, the `.deb`, the build image |
| `scripts/package-release.sh` | picks the platform, checks, prints the SHA-256 |
| `.github/workflows/release.yml` (new) | both, without secrets |

---

### Task 1: The notices of the GPUI build, on both platforms

**Files:** Modify `scripts/third-party-notices.sh`, `.github/workflows/ci.yml`; add texts under `scripts/licence-texts/`.

**What was counted at ac33ca57** (normal dependencies of `vizdaw-gpui`, `vizdaw-scan` and `vizdaw-mcp`, read with `cargo metadata --offline`): 389 crates for the Mac, 497 for Linux, all with allowed licences; 51 and 29 have no licence file in their package.

**Interfaces:** `third-party-notices.sh [--target <triple>] [out-file]`; the default target is the host. `ROOTS = ["vizdaw-gpui", "vizdaw-scan", "vizdaw-mcp"]`.

**Rules**
- The Swift packages section, `app/Package.resolved` and `VIZDAW_SWIFT_CHECKOUTS` go. The header says "VizDAW", not "VizDAW.app", and the version is `vizdaw-gpui`'s.
- **Licence check:** parse each crate's expression (`OR`, `AND`, `WITH`, `/`, `+`). It must be satisfiable from the list in Global Constraints, else the script fails and names the crate. A crate with no `license` field fails too.
- **No text in the package:** when the expression offers Apache-2.0, print "Used under Apache-2.0" and the Apache text (`scripts/licence-texts/apache-2.0/LICENSE`, the same text as the one `objc2` has). Else the project's own text from `scripts/licence-texts/<project>/` (a file plus a line in `SOURCE` with the URL and commit). By today's lists that means the MIT-only `objc2` family (texts present), `seahash`, `taffy`, `harfrust`, `xim-ctext` and `xim-parser`; `uniffi` is present.
- **A NOTICE file alone is not a licence text** (the backlog's leftover): require one that isn't `notice*`, and print NOTICE as well.
- **MPL-2.0 crates** (`uniffi`, `symphonia`, the CSS ones) each get a "Source Code Form:" line with their repository and version.
- **New sections:** "Fonts in the interface toolkit": the two folders' licence files from the GPUI checkout (found from the `gpui` package's manifest path), and the script fails when `include_bytes!` in `gpui*`'s `src` names a font folder without a listed text. "Sounds": on a Linux target, `target/soundfont/out/licences/*` (a missing folder fails with `VIZDAW_REQUIRE_SOUNDFONT=1`, else it says "not in this build"). Keep the icon, XSD, AAF and VST 3 sections.
- The output stays deterministic: two runs are byte-identical.

- [ ] **Step 1: Change the CI step first** ("Third-party notices build offline"): run it for both targets (`cargo fetch --locked`, no `--target`), and grep each output for `^gpui `, `^quick-xml `, `^cfb `, `^vst3 `, `^VST 3 SDK 3.8.0 `, "Interface icons", "SIL OPEN FONT LICENSE"; and that no line has "SymbioticBrand".
- [ ] **Step 2: Run the greps by hand.** Expected: FAIL (`gpui` is missing).
- [ ] **Step 3: Change the script.** Delete `scripts/licence-texts/` entries only when no target uses them.
- [ ] **Step 4: Show that it bites** (Review Focus 1): remove `taffy`'s text, run, see it named; put it back. Put `"GPL-2.0-only"` in place of one crate's licence in a copy of the metadata, run on it (`VIZDAW_NOTICES_METADATA=<file>`), see it refused.
- [ ] **Step 5: Run both targets twice**, compare with `cmp`.
- [ ] **Step 6: Commit** `notices: cover the GPUI build on macOS and Linux`.

### Task 2: The Mac package

**Files:** Create `scripts/brand-env.sh`; modify `scripts/{make-gpui-app,package-release,install-test-app}.sh`, `crates/core-control/tests/version.rs`, `crates/core-ffi/tests/wording.rs:451`, `crates/vizctl/src/launch.rs:260`; delete `scripts/make-app.sh`.

**Interfaces:**
- `scripts/brand-env.sh` is sourced. It is today's block of `make-gpui-app.sh` (:17-38), unchanged: it exports `VIZDAW_BRAND_ICONS` or unsets it, sets `brand`, and exits as before for `VIZDAW_NO_BRAND` and `VIZDAW_REQUIRE_BRAND`.
- `scripts/make-gpui-app.sh package` makes `dist/VizDAW.app` from a release build; `debug` and `release` still make `target/VizDAW-GPUI.app`, with the same plist but for the added keys.

**Rules for `package`**
- `MACOSX_DEPLOYMENT_TARGET=14.0`; `CFBundleIdentifier` `org.vizdaw.VizDAW`; `CFBundleName` and `CFBundleDisplayName` `VizDAW`; `LSMinimumSystemVersion` `14.0`; `CFBundleShortVersionString` read from `[workspace.package]` (the `awk` line in `package-release.sh`); `CFBundleVersion` from `git rev-list --count HEAD`. All modes get the version keys.
- `Resources/Licences/` holds `LICENSE`, `THIRD-PARTY.txt` (Task 1, host target) and `Multi-Q/` with every file `build-multiq.sh` wrote, checked with `diff -r`. The notices run before the app folder is wiped. `debug` skips `THIRD-PARTY.txt`.
- No glyph file is in the bundle except inside `AppIcon.icns` and the binary.

- [ ] **Step 1: Write the failing tests.** `version.rs` reads `make-gpui-app.sh` in place of `make-app.sh`, and asserts that it writes `CFBundleShortVersionString` with no literal, reads `[workspace.package]`, and contains `org.vizdaw.VizDAW`. `wording.rs` looks for `make-gpui-app.sh`.
- [ ] **Step 2: Run** `cargo test -p core-control --test version` and `cargo test -p core-ffi --test wording`. Expected: FAIL.
- [ ] **Step 3: Change the scripts.** `package-release.sh` calls `VIZDAW_REQUIRE_BRAND` through, checks the version as now, and zips with `ditto`. Mentions of `make-app.sh` in comments, `.gitignore` and the messages are updated; `scripts/build-ffi.sh` and `swift.sh` stay (the retired app's reference).
- [ ] **Step 4: Run** `VIZDAW_NO_BRAND=1 scripts/package-release.sh` (5400 s alarm). Check: `codesign --verify --deep --strict dist/VizDAW.app`; `plutil -lint`; `find dist/VizDAW.app -name '*.svg'` prints nothing; `otool -l` says minos 14.0 for the three binaries. `VIZDAW_REQUIRE_BRAND=1 VIZDAW_BRAND_SOURCE=/nonexistent scripts/package-release.sh` exits 1 before any cargo build (Review Focus 2). `git status` is clean.
- [ ] **Step 5: The e2e** against the packaged app, one test: `VIZDAW_E2E_APP=dist/VizDAW.app VIZDAW_AUDIO=offline cargo test -p vizctl --test e2e_gpui -- --ignored --exact gpui_audio_import_plays_and_reports_media`.
- [ ] **Step 6: Commit** `release: the Mac package is the GPUI app`.

### Task 3: Signing and notarizing, when there is a Developer ID

**Files:** Create `scripts/sign-macos.sh`, `packaging/macos/entitlements.plist`; modify `scripts/package-release.sh`.

**Interfaces:** `scripts/sign-macos.sh <app>`. Reads `VIZDAW_SIGN_ID` (an identity in the keychain) and `VIZDAW_NOTARY_PROFILE` (a `notarytool store-credentials` profile). It takes no password and prints none.

**Rules**
- **No `VIZDAW_SIGN_ID`:** ad hoc, inner code first, then Ruling 4's notice on stderr, exit 0.
- **With it:** `--options runtime --timestamp`, inside out: `Multi-Q.clap`, `Multi-Q.component`, `vizdaw-scan`, `vizdaw-mcp`, then the app. The entitlements go on the app and `vizdaw-scan` only, because both load other people's plug-ins: `com.apple.security.device.audio-input` (app only), `com.apple.security.cs.disable-library-validation`, `com.apple.security.cs.allow-jit`, `com.apple.security.cs.allow-unsigned-executable-memory`. Never `get-task-allow`.
- **With the profile too:** zip, `xcrun notarytool submit --wait`, `xcrun stapler staple`, `spctl -a -vv`, then make the final zip from the stapled app. Without the profile: the notice says signed but not notarized. A refused submission fails the script and prints the log's command.

- [ ] **Step 1: Write the script and the plist;** `plutil -lint packaging/macos/entitlements.plist`.
- [ ] **Step 2: Run without variables.** Expected: the exact notice, exit 0, `codesign --verify --deep --strict` passes.
- [ ] **Step 3: Check the signed path without an identity:** `VIZDAW_SIGN_ID=none-such scripts/sign-macos.sh <a copy>` exits non-zero and leaves no zip. `VIZDAW_SIGN_DRY_RUN=1` prints the commands in order; the report shows them.
- [ ] **Step 4:** The real run is the owner's (M49's second half), and it is what proves Review Focus 5.
- [ ] **Step 5: Commit** `release: sign and notarize when there is a Developer ID`.

### Task 4: The Linux package

**Files:** Create `scripts/package-linux.sh`, `packaging/linux/{build-deps.sh,Containerfile}`; modify `packaging/linux/org.vizdaw.VizDAW.desktop`, `crates/vizdaw-gpui/tests/open_files.rs`, every `WindowOptions` made in `crates/vizdaw-gpui/src` (9 files; `grep -rn "WindowOptions {"`).

**Interfaces:** `scripts/package-linux.sh` makes `dist/linux/vizdaw_<version>_amd64.deb` and leaves its tree in `dist/linux/root/`. `scripts/package-linux.sh --in-container` runs itself in the image of `packaging/linux/Containerfile` with `podman` (or `docker`), the repo mounted, its own `target` under `target/release-container/`.

**The tree** (`usr/`):

| Path | From |
|---|---|
| `bin/{vizdaw-gpui,vizdaw-scan,vizdaw-mcp}` | release build, stripped, without `screenshot` |
| `lib/vizdaw/plugins/Multi-Q.clap` | `scripts/build-multiq.sh` |
| `share/vizdaw/sounds/FluidR3_GM.sf2` | `scripts/fetch-soundfont.sh` |
| `share/vizdaw/Licences/{LICENSE,THIRD-PARTY.txt,Multi-Q/}` | as the Mac's |
| `share/applications/org.vizdaw.VizDAW.desktop`, `share/mime/packages/org.vizdaw.VizDAW.xml` | `packaging/linux` |
| `share/icons/hicolor/{48x48,128x128,256x256,512x512}/apps/org.vizdaw.VizDAW.png` | `rsvg-convert` of `glyph-39.svg`, with the brand only. Pictures, as on the Mac: never the artwork's SVG (Ruling 10) |
| `share/doc/vizdaw/copyright` | made: the licence, where the source is (the repository and the commit), the pointers to `Licences/` |

**Rules**
- `Depends` is `dpkg-shlibdeps`'s answer for the three programs and Multi-Q, plus what is loaded at run time. Find those with `strings` on the binary for `lib*.so.*` names and `grep -rn dlopen` in the GPUI pin's Linux crates: at least `libvulkan1`, `libxkbcommon-x11-0`, `libwayland-client0`. `Recommends: mesa-vulkan-drivers | vulkan-icd, pipewire, xdg-desktop-portal`.
- No maintainer scripts: dpkg's triggers refresh the MIME, desktop and icon caches. So an upgrade or removal touches nothing in a home (Review Focus 4).
- `dpkg-deb --build --root-owner-group`, files 0644 and programs 0755, `SOURCE_DATE_EPOCH` from the commit.
- The desktop entry gains `Icon=org.vizdaw.VizDAW`, `StartupWMClass=org.vizdaw.VizDAW` and `Comment=Record, edit and mix MIDI and audio`. Each window's options get `app_id: Some(APP_ID.into())`, with `pub const APP_ID: &str = "org.vizdaw.VizDAW"` in `lib.rs`. A source test counts that no `WindowOptions {` lacks it.
- `build-deps.sh` is the one apt list: README's GPUI packages, H5's JUCE list, H3's. `Containerfile` is `FROM ubuntu:24.04`, that script, `git curl python3 dpkg-dev librsvg2-bin`, and the stable Rust toolchain.
- The glyphs by `brand-env.sh`, as on the Mac. In the container the checkout is mounted read-only at `VIZDAW_BRAND_SOURCE`.
- A missing Multi-Q, font or licence file stops the script.

- [ ] **Step 1: Write the failing tests:** `the_desktop_entry_names_what_arguments_open` gains the three keys; a new `every_window_has_the_app_id` scans `src`. Run `cargo test -p vizdaw-gpui --test open_files`. Expected: FAIL.
- [ ] **Step 2: Implement** the entry, `APP_ID` and the scripts.
- [ ] **Step 3: Build it on the box** (or CI): `VIZDAW_NO_BRAND=1 scripts/package-linux.sh --in-container`. Then `dpkg-deb -I` and `-c`, `desktop-file-validate`, `xmllint --noout` on the MIME file.
- [ ] **Step 4: Prove it on clean systems** (Review Focus 3): in fresh `ubuntu:24.04` and `ubuntu:26.04` containers, `apt-get install -y ./vizdaw_*_amd64.deb`, then `ldd` on the programs (nothing "not found"), `xdg-mime query filetype` on a `.dawproject`, and under `xvfb-run` with `VIZDAW_AUDIO=offline` and a temporary home: launch, `vizctl` reads `state.get document`, a screenshot answers, quit. Then `apt-get remove`: the temporary home is untouched.
- [ ] **Step 5: With the glyphs missing,** `VIZDAW_REQUIRE_BRAND=1` exits 1 before cargo. `git status` is clean.
- [ ] **Step 6: Commit** `release: a .deb for Linux`.

### Task 5: The release workflow

**Files:** Create `.github/workflows/release.yml`.

- Triggers: `workflow_dispatch` and tags `v*`. **Never `pull_request`.** `permissions: contents: read`. No `secrets.` anywhere.
- `linux`: `runs-on: ubuntu-latest`, `container: ubuntu:24.04`; installs `git` and `curl` and runs `packaging/linux/build-deps.sh` first; caches `target/multiq/out` and `target/soundfont/out` under this job's own keys; `VIZDAW_NO_BRAND=1 scripts/package-release.sh`; Task 4 Step 4's install checks; uploads the `.deb`.
- `macos`: the self-hosted runner, as in `ci.yml`; `VIZDAW_NO_BRAND=1 scripts/package-release.sh`; uploads the zip. Its ad hoc notice is expected.
- Artifact names say `standard-icons-unsigned`, so nobody publishes them as official.
- On a tag, the first step fails unless the tag is `v` and the version in `Cargo.toml`.

- [ ] **Step 1: Write it.** Check: `grep -c "secrets\." .github/workflows/release.yml` prints 0; `python3 -c` loads the YAML.
- [ ] **Step 2: Commit** `ci: a release workflow for both packages`.
- [ ] **Step 3: The controller runs it** once by `workflow_dispatch` after the push, and puts the run number in the Outcome.

### Task 6: 27.1.0 and About

**Files:** `Cargo.toml`, `Cargo.lock`, `crates/core-control/{src/registry.rs:989,tests/version.rs,tests/co_producer.rs:3754}`, `crates/core-control/src/co_producer.rs` and other comments that state a current fact about 26.0.0, `crates/vizdaw-gpui/src/{main,lib,menus}.rs`, `crates/vizdaw-app/src/about.rs` (new).

**Interfaces:** `vizdaw_app::about::{MENU_ITEM = "About VizDAW", title() -> String /* "VizDAW 27.1.0" */, TEXT}`; `TEXT` is `licences::PRODUCT_LINE`, a space and `licences::AGPL_LINE`.

- [ ] **Step 1: Write the failing tests.** `version.rs` expects `27.1.0` in both places and that `grep` of `crates/*/src` finds `26.0.0` only in comments. `vizdaw-gpui/tests/menus.rs`: "About VizDAW" is the app menu's first item, and choosing it shows the alert with that title. A unit test: `--version` prints `VizDAW 27.1.0` and opens nothing.
- [ ] **Step 2: Run** them. Expected: FAIL with 26.0.0.
- [ ] **Step 3: Change** the version and the sentence (`… cannot be read or written this way in this version: move the VCA with mixer.set_vca instead`), then `cargo metadata --offline >/dev/null` to update `Cargo.lock`. Look at `git diff Cargo.lock`: only workspace versions change. Add About with the existing alert window, so it works with no project open.
- [ ] **Step 4: Run** `cargo test --workspace`. Expected: PASS. Fixtures that hold a version string are regenerated the way their header says, and named in the report.
- [ ] **Step 5: Commit** `release: version 27.1.0`.

### Task 7: The docs

- [ ] **`packaging/README.md`** (new, one page), the release list in order: both platforms' checklists and open manual checks; the version; CI green; `VIZDAW_REQUIRE_BRAND=1 scripts/package-release.sh` on the Mac and, with `--in-container`, on the box; the checksums; install checks M49 and L63; then the owner's tag and GitHub release. It also says what source each package offers (the tag, Multi-Q's `SOURCE.txt`, the font's).
- [ ] **README:** installing the `.deb` and the zip (with Open Anyway while there is no Developer ID); the licence section stops saying "will"; "Platforms" names the glibc floor (Ubuntu 24.04 or newer, x86_64).
- [ ] **Backlog:** strike the six rows of the Spec line, the Developer ID one as "scripted, waits for the owner's identity"; add "Other Linux packages" (tarball, AppImage, Arm).
- [ ] **Checklist:** `docs/superpowers/specs/2026-11-22-parity-checklist.md`: the Licences row gets `THIRD-PARTY.txt` on both platforms; About gets a row.
- [ ] **Manual checks** (first check the numbers are free in every branch): **M49**, the Mac package on a Mac that never had VizDAW: unzip, open (with Open Anyway if unsigned), allow the microphone, scan and open a third-party AU, CLAP and VST3 editor, About, Licences; double-click a song. Repeat with the signed one. **L63**, the `.deb` on the desktop: install, start from the menu, the icon in the panel and the launcher, open a MIDI file from the file manager, a plug-in editor under XWayland, the EQ and the Built-in Synth, Licences, About; then upgrade over it and remove it: songs and settings stay.
- [ ] **Commit** `docs: packaging and the release`.

## Risks

- **The Mac mini is a self-hosted runner of a public repository.** GitHub advises against that: anyone's pull request can run code there ([guide](https://docs.github.com/en/actions/reference/security/secure-use)). Keep the Developer ID key off that machine, or run the runner as another macOS user, and require approval for outside contributors' workflows. This is the owner's setting; the plan only makes sure the release workflow adds no trigger for pull requests.
- **GPUI's run-time libraries** are found by `strings` and a clean-container launch, which needs software Vulkan there.
- **A 24.04 build of Multi-Q and GPUI** hasn't been tried since the pins moved; CI's Ubuntu 24.04 runs of earlier slices suggest it works.

## Outcome

Filled in by the controller: the packages, their SHA-256, the workflow run and what is unsigned.
