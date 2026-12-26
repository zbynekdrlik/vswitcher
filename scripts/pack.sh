#!/usr/bin/env bash
# Makes the archive of a release: every program that runs on a strih, the pages with Chromium, the units of systemd.
# What is in it, and how it is installed: docs/INSTALL.md.
#   CEF_PATH=<where Chromium is kept> scripts/pack.sh <directory for the archive>
set -euo pipefail
: "${CEF_PATH:?the directory in which Chromium is kept between the builds}"
out=$(realpath -m "${1:?the directory for the archive}")
cd "$(dirname "$0")/.."
version=$(sed -n 's/^version = "\([0-9.]*\)"$/\1/p' Cargo.toml | head -n 1)
name=vswitcher-v${version:?there is no version in Cargo.toml}
to=$out/$name
if [ -e "$to" ]; then
    echo "$to is there already" >&2
    exit 1
fi

scripts/build-ui.sh
cargo build --release --locked -p vs-engine -p vs-live -p vs-media -p vs-out -p vs-view
cargo build --release --locked -p vs-server --features ui
cargo build --release --locked --manifest-path crates/vs-tray/Cargo.toml
mkdir -p "$to"/{bin,systemd}
from=${CARGO_TARGET_DIR:-target}/release
install -m 755 "$from"/vswitcher-{engine,live,media,output,server,view} "$to/bin/"
install -m 755 "${CARGO_TARGET_DIR:-crates/vs-tray/target}/release/vswitcher-tray" "$to/bin/"
scripts/pack-pages.sh "$to/pages"
# The simulator is not for a strih.
find systemd -type f ! -name '*-sim.service' -exec install -m 644 -t "$to/systemd" {} +

cd "$to"
find . -type f -printf '%P\0' | sort -z | xargs -0 sha256sum > ../sums
mv ../sums SHA256SUMS
cd "$out"
tar --create --zstd --file "$name-linux-amd64.tar.zst" --sort=name --owner=0 --group=0 --numeric-owner "$name"
rm -r "${to:?}"
sha256sum "$name-linux-amd64.tar.zst" > SHA256SUMS
ls -l "$name-linux-amd64.tar.zst"
