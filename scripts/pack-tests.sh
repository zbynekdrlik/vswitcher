#!/usr/bin/env bash
# The tests that need a real card, as an archive that runs without this folder and without cargo: rig_test.py takes
# it to the strih. In release, because in a debug build the pictures come too late.
#   scripts/pack-tests.sh <archive.tar.zst>
set -euo pipefail
cd "$(dirname "$0")/.."
cargo nextest archive --locked --release -p vs-view -p vs-engine -p vs-out --features vs-out/card \
    --lib --test card --archive-file "${1:?the archive}"
