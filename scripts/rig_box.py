"""The part of rig_test.py that runs on the strih: what cuts there, the switch between OBS and vswitcher, and the guard.

    rig_box.py begin | wind | guard | use | end

`begin` writes down what cuts and starts the guard. The guard puts that back when nobody has wound it up for 90 s, so a
test that died gives the strih back while the lease of the rig is still its own (dcontroller's terms, vswitcher#39).
"""

import fcntl
import json
import os
import shutil
import socket
import subprocess
import sys
import time
import urllib.request
from pathlib import Path

HOME = Path(os.environ.get("VSW_RIG", "/dev/shm/vsw-rig"))
RECORDINGS = os.environ.get("VSW_RIG_RECORDINGS", "/srv/_REC/")
PROC = Path(os.environ.get("VSW_RIG_PROC", "/proc"))
STATUS = {"vswitcher": os.environ.get("VSW_RIG_VSWITCHER", "http://127.0.0.1:8780"),
          "obs": os.environ.get("VSW_RIG_OBS", "http://127.0.0.1:8899")}
UNWOUND_S = float(os.environ.get("VSW_RIG_UNWOUND_S", "90"))
LOOK_S = min(5.0, UNWOUND_S / 5)
SWITCH_S = 40
TESTS = "vsw-rig-test.service"
GUARD = "vsw-rig-guard.service"
# The program of the strih over NDI. stream-snv holds it as its spare picture, and finds it by the port.
SPARE = 5961
STREAM = os.environ.get("VSW_RIG_STREAM", "stream-snv.lan")


def ask(url: str) -> dict:
    with urllib.request.urlopen(url, timeout=5) as answer:
        return json.load(answer)


def cuts() -> str:
    """Which of the two is on: `vswitcher`, `obs` or `nothing`. Fails when one of them does not say."""
    on = [name for name, at in STATUS.items() if ask(f"{at}/api/status")["state"] == "on"]
    if len(on) > 1:
        raise RuntimeError("OBS and vswitcher both say that they are on")
    return on[0] if on else "nothing"


def use() -> list[str]:
    """Why the strih must be left alone now. What cannot be read counts as in use."""
    try:
        found = cuts()
        if found == "vswitcher" and ask(f"{STATUS['vswitcher']}/api/v1/state")["recording"]["active"]:
            return ["vswitcher records"]
    except (OSError, ValueError, KeyError, RuntimeError) as error:
        return [f"what cuts was not read: {error}"]
    if found != "obs":
        return []
    programs = [one.parent for one in PROC.glob("[0-9]*/comm") if one.read_text().strip() == "obs"]
    if not programs:
        return ["OBS is on, and its program was not found"]
    try:
        files = [os.readlink(one) for program in programs for one in (program / "fd").iterdir()]
    except OSError as error:
        return [f"the files of OBS were not read: {error}"]
    return ["OBS records"] if any(name.startswith(RECORDINGS) for name in files) else []


def units() -> Path:
    """Where systemd takes a unit from before it looks at the installed ones. Empty after each boot."""
    return Path(os.environ["XDG_RUNTIME_DIR"]) / "systemd/user.control"


def switch(to: str) -> None:
    """Lets `to` cut, and fails when it does not say so."""
    if to == "nothing":
        for at in STATUS.values():
            off = urllib.request.Request(f"{at}/api/state", b'{"state":"off"}', {"Content-Type": "application/json"},
                                         method="PUT")
            urllib.request.urlopen(off, timeout=10).close()
    else:
        subprocess.run(["strih-cutter", to], check=True, timeout=SWITCH_S)
    until = time.monotonic() + SWITCH_S
    while (now := cuts()) != to:
        if time.monotonic() > until:
            raise RuntimeError(f"{now} is on and not {to}")
        time.sleep(0.5)


def installed_again() -> None:
    """Takes away the units of a release under test, so that the installed programs run."""
    if not (tried := list(units().glob("vswitcher-*.service"))):
        return
    for unit in ("vswitcher.target", "vswitcher-*.service"):
        subprocess.run(["systemctl", "--user", "stop", unit], check=True, timeout=SWITCH_S)
    for file in tried:
        file.unlink()
    subprocess.run(["systemctl", "--user", "daemon-reload"], check=True, timeout=SWITCH_S)
    subprocess.run(["systemctl", "--user", "start", "vswitcher-server.service", "vswitcher-tray.service"], check=True,
                   timeout=SWITCH_S)
    until = time.monotonic() + SWITCH_S
    while True:
        try:
            ask(f"{STATUS['vswitcher']}/api/status")
            break
        except OSError:
            if time.monotonic() > until:
                raise
            time.sleep(0.5)
    print("the installed vswitcher is back", flush=True)


def put_back() -> None:
    """What `begin` found cuts again. The guard and `end` may come at once: the second one finds it done."""
    with (HOME / "lock").open("w") as lock:
        fcntl.flock(lock, fcntl.LOCK_EX)
        subprocess.run(["systemctl", "--user", "stop", TESTS], check=False, capture_output=True, timeout=SWITCH_S)
        installed_again()
        before = (HOME / "before").read_text()
        if cuts() != before:
            switch(before)
            print(f"{before} cuts again", flush=True)


def begin() -> None:
    if subprocess.run(["systemctl", "--user", "is-active", "--quiet", GUARD], check=False).returncode == 0:
        raise RuntimeError("the guard of another run is still there")
    if busy := use():
        shutil.rmtree(HOME)
        raise RuntimeError("; ".join(busy))
    (HOME / "before").write_text(cuts())
    wind()
    subprocess.run(["systemd-run", "--user", "--quiet", "--collect", f"--unit={GUARD}", sys.executable, "-I",
                    str(Path(__file__).resolve()), "guard"], check=True)
    print(f"{(HOME / 'before').read_text()} cuts, the guard runs", flush=True)


def wind() -> None:
    (HOME / "wound").touch()


def guard() -> None:
    while time.time() - (HOME / "wound").stat().st_mtime < UNWOUND_S:
        time.sleep(LOOK_S)
    print(f"nobody wound it up for {UNWOUND_S:.0f} s", flush=True)
    while True:
        try:
            return put_back()
        except (OSError, ValueError, RuntimeError, subprocess.SubprocessError) as error:
            print(f"not put back yet: {error}", flush=True)
            time.sleep(LOOK_S)


def spare() -> bool:
    """Whether stream-snv has the program of the strih as its spare picture again (camera-box, vswitcher#39)."""
    stream, until = socket.gethostbyname(STREAM), time.monotonic() + SWITCH_S
    while time.monotonic() < until:
        lines = subprocess.run(["ss", "-Htn", "state", "established", f"sport = :{SPARE}"], check=True,
                               capture_output=True, text=True).stdout.splitlines()
        if any(line.split()[-1].startswith((f"{stream}:", f"[::ffff:{stream}]:")) for line in lines):
            return True
        time.sleep(1)
    return False


def end() -> bool:
    """The guard goes last, so that it is still there when this fails."""
    put_back()
    print(f"at the end: {cuts()}", flush=True)
    good = not (HOME / "over").exists() or spare()
    if not good:
        print(f"`Zaloha kamera` of stream-snv is not connected to port {SPARE}", flush=True)
    subprocess.run(["systemctl", "--user", "stop", GUARD], check=False, capture_output=True)
    shutil.rmtree(HOME)
    return good


def main() -> int:
    os.environ.setdefault("XDG_RUNTIME_DIR", f"/run/user/{os.getuid()}")
    what = sys.argv[1]
    if what == "use":
        busy = use()
        print("\n".join(busy) or "free")
        return 1 if busy else 0
    if what == "end":
        return 0 if end() else 1
    {"begin": begin, "wind": wind, "guard": guard}[what]()
    return 0


if __name__ == "__main__":
    sys.exit(main())
