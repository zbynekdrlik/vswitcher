#!/usr/bin/env bash
# Installs the archive of `pack.sh` in a home folder of its own, as docs/INSTALL.md says, and sees that it is whole:
# every program starts and says the version, the units fit the programs, and the server has its page.
#   scripts/check-pack.sh <directory with the archive>
set -euo pipefail
from=$(realpath "${1:?the directory with the archive}")
(cd "$from" && sha256sum --check --strict SHA256SUMS)
archive=$(ls "$from"/vswitcher-v*-linux-amd64.tar.zst)
name=$(basename "$archive" -linux-amd64.tar.zst)
version=${name#vswitcher-v}

home=$(mktemp -d)
server=
trap '[ -z "$server" ] || kill "$server"; rm -r "${home:?}"' EXIT
lib=$home/.local/lib
units=$home/.config/systemd/user
mkdir -p "$lib" "$units"
tar --extract --file "$archive" --directory "$lib"
ln -s "$name" "$lib/vswitcher"
cp "$lib"/vswitcher/systemd/* "$units/"
(cd "$lib/vswitcher" && sha256sum --check --strict --quiet SHA256SUMS)

for program in "$lib"/vswitcher/bin/* "$lib/vswitcher/pages/vswitcher-pages"; do
    said=$("$program" --version)
    echo "$said"
    [ "${said% *}" = "$(basename "$program")" ] || { echo "$program calls itself ${said% *}" >&2; exit 1; }
    [ "${said##* }" = "$version" ] || { echo "$program is not of version $version" >&2; exit 1; }
done

# It names a program that is not there, and a line that systemd does not understand. The user of this home is asked
# for: `%h` in the units.
found=$(HOME=$home systemd-analyze --user --man=no verify "$units"/vswitcher* 2>&1 | grep vswitcher || true)
[ -z "$found" ] || { echo "$found" >&2; exit 1; }
for unit in "$units"/*.service; do
    program=$(sed -n 's/^ExecStart=%h\([^ ]*\).*/\1/p' "$unit")
    [ -x "$home${program:?$unit starts nothing}" ] || { echo "$unit starts $program, which is not there" >&2; exit 1; }
done

at=127.0.0.1:18799
"$lib/vswitcher/bin/vswitcher-server" --listen "$at" --link "$home/engine.sock" --machine "$home/none" > "$home/log" &
server=$!
for _ in $(seq 50); do
    status=$(curl --silent --fail "http://$at/api/status") && break
    sleep 0.1
done
grep -qF "\"version\":\"$version\"" <<< "$status"
page=$(curl --silent --fail "http://$at/")
wasm=$(grep -oE '/[^"]*\.wasm' <<< "$page" | head -n 1)
curl --silent --fail --output "$home/page.wasm" "http://$at${wasm:?the server has no page}"
echo "$name is whole"
