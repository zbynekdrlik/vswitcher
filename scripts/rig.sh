#!/usr/bin/env bash
# rig_test.py with the key of the lease, which only this account has and which is never shown.
#   scripts/rig.sh card <card.tar.zst> [--at snv|pp] [--run NAME] [--url WHERE]
#   scripts/rig.sh release <vswitcher-vX.Y.Z-linux-amd64.tar.zst> [--at snv|pp] [--run NAME] [--url WHERE]
set -euo pipefail
# Whoever ends this ends rig_test.py, which puts the strih back and gives the lease back. What stands between them would
# kill it before that is done, so it does not hear the signal.
trap '' INT TERM HUP
exec python3 ~/devel/airuleset/airuleset.py secret exec --file ~/.secrets/rig-lease-token --env RIG_LEASE_TOKEN -- \
    python3 "$(dirname "$(realpath "$0")")/rig_test.py" "$@"
