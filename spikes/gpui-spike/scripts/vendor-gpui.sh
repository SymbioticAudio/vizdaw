#!/bin/sh
# Rebuilds patches/gpui: crates.io gpui 0.2.2 plus
# patches/gpui-x11-window-handle.patch (X11Window::window_handle back-ported
# from GPUI main). Run once before building, on each machine.
set -e
cd "$(dirname "$0")/.."
cargo fetch --manifest-path Cargo.toml >/dev/null 2>&1 || true
src=$(ls -d "${CARGO_HOME:-$HOME/.cargo}"/registry/src/*/gpui-0.2.2 | head -1)
rm -rf patches/gpui
cp -R "$src" patches/gpui
rm -f patches/gpui/.cargo_vcs_info.json patches/gpui/Cargo.toml.orig
patch -d patches/gpui -p1 < patches/gpui-x11-window-handle.patch
