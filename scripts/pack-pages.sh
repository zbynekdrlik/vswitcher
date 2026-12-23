#!/usr/bin/env bash
# Puts vswitcher-pages and the files of Chromium into a directory. It runs from there, wherever that is.
#   CEF_PATH=<where Chromium is kept> scripts/pack-pages.sh <directory>
set -euo pipefail
: "${CEF_PATH:?the directory in which Chromium is kept between the builds}"
to=$(realpath -m "${1:?the directory to fill}")
cd "$(dirname "$0")/.."
cargo build --release --locked -p vs-pages --features chromium
from=${CARGO_TARGET_DIR:-target}/release
mkdir -p "$to/locales"
install -m 755 "$from/vswitcher-pages" "$to/"
# With what it needs to find errors in Chromium itself, the library is five times as large.
strip --strip-unneeded -o "$to/libcef.so" "$from/libcef.so"
# The rest of the libraries draws on the processor when there is no card.
install -m 755 "$from"/{libvk_swiftshader.so,libvulkan.so.1} "$to/"
install -m 644 "$from"/{icudtl.dat,v8_context_snapshot.bin,vk_swiftshader_icd.json,CREDITS.html} "$from"/*.pak "$to/"
install -m 644 "$from/locales/en-US.pak" "$to/locales/"
du -sh "$to"
