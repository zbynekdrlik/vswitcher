#!/usr/bin/env bash
# Makes the page for a browser. A program built after it with `--features ui` has the page in it.
set -euo pipefail
cd "$(dirname "$0")/../crates/vs-ui"
trunk build --release --locked
# What Trunk keeps there for itself.
find dist -name '.*' -type f -delete
du -ch dist/* | tail -n 1
