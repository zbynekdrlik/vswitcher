#!/usr/bin/env python3
"""Fails when the version of the workspace is not above the one at a git ref.

    version_check.py origin/main

A ref without a Cargo.toml passes: it is from before the code.
"""

import re
import subprocess
import sys
import tomllib
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent


def version(manifest: str) -> tuple[int, ...]:
    text = tomllib.loads(manifest)["workspace"]["package"]["version"]
    if not re.fullmatch(r"\d+\.\d+\.\d+", text):
        raise ValueError(f"the version {text!r} is not X.Y.Z")
    return tuple(int(part) for part in text.split("."))


def manifest_at(ref: str, root: Path = ROOT) -> str | None:
    def git(*args: str) -> str:
        done = subprocess.run(
            ["git", *args], cwd=root, check=True, capture_output=True, text=True
        )
        return done.stdout

    if not git("ls-tree", "--name-only", ref, "Cargo.toml"):
        return None
    return git("show", f"{ref}:Cargo.toml")


def problem(here: str, there: str | None) -> str | None:
    if there is None or version(here) > version(there):
        return None
    shown = [".".join(map(str, version(v))) for v in (here, there)]
    return f"the version {shown[0]} is not above {shown[1]}; raise it in Cargo.toml"


def main() -> int:
    if len(sys.argv) != 2:
        print(__doc__, file=sys.stderr)
        return 2
    here = (ROOT / "Cargo.toml").read_text(encoding="utf-8")
    found = problem(here, manifest_at(sys.argv[1]))
    if found:
        print(found, file=sys.stderr)
        return 1
    return 0


if __name__ == "__main__":
    sys.exit(main())
