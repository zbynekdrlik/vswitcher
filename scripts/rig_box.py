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
# `end` ends with this when what cut before cuts again, and something else is wrong.
BACK = 4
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
        if found == "vswitcher":
            state = ask(f"{STATUS['vswitcher']}/api/v1/state")
            if any(one["active"] for one in (state["recording"], *state["cameraRecordings"].values())):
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


def power(name: str, state: str) -> None:
    """The switch that OBS and vswitcher have each for itself."""
    body = json.dumps({"state": state}).encode()
    urllib.request.urlopen(urllib.request.Request(f"{STATUS[name]}/api/state", body, {"Content-Type": "application/json"},
                                                  method="PUT"), timeout=10).close()


def switch(to: str) -> None:
    """Lets `to` cut, and fails when it does not say so. That one of the two does not answer stops nothing."""
    if to == "nothing":
        for name in STATUS:
            power(name, "off")
    else:
        subprocess.run(["strih-cutter", to], check=True, timeout=SWITCH_S)
    until = time.monotonic() + SWITCH_S
    while True:
        try:
            now = cuts()
        except (OSError, ValueError, KeyError) as error:
            now = f"what cuts was not read ({error})"
        if now == to:
            return
        if time.monotonic() > until:
            raise RuntimeError(f"{now}, and it should be {to}")
        time.sleep(0.5)


def systemctl(*what: str) -> None:
    subprocess.run(["systemctl", "--user", *what], check=True, timeout=SWITCH_S)


def installed_again() -> None:
    """Takes away the units of a release under test, so that the installed programs run. All of it can be done again when
    it broke off. The target is disabled too, as it was when vswitcher did not cut: else it would start with the box."""
    systemctl("disable", "--now", "vswitcher.target")
    systemctl("stop", "vswitcher-*.service")
    for file in units().glob("vswitcher-*.service"):
        file.unlink()
    systemctl("daemon-reload")
    systemctl("start", "vswitcher-server.service", "vswitcher-tray.service")
    until = time.monotonic() + SWITCH_S
    while True:
        try:
            ask(f"{STATUS['vswitcher']}/api/status")
            break
        except OSError:
            if time.monotonic() > until:
                raise
            time.sleep(0.5)
    (HOME / "installed").touch()
    print("the installed vswitcher is back", flush=True)


def put_back() -> None:
    """What `begin` found cuts again. The guard and `end` may come at once: the second one finds it done."""
    with (HOME / "lock").open("w") as lock:
        fcntl.flock(lock, fcntl.LOCK_EX)
        subprocess.run(["systemctl", "--user", "stop", TESTS], check=False, capture_output=True, timeout=SWITCH_S)
        before, trouble = (HOME / "before").read_text(), None
        if (HOME / "over").exists() and not (HOME / "installed").exists():
            try:
                installed_again()
            except (OSError, ValueError, subprocess.SubprocessError) as error:
                # The picture of the strih comes before the order in its units.
                trouble = error
        if trouble or cuts() != before:
            switch(before)
            print(f"{before} cuts again", flush=True)
        if trouble:
            raise RuntimeError(f"the installed vswitcher is not back: {trouble}")


def clear() -> None:
    """Nothing of a run stays in the memory of the strih, and nothing of it gets into the next one."""
    for one in HOME.iterdir():
        if one.name != Path(__file__).name:
            shutil.rmtree(one) if one.is_dir() else one.unlink()


def begin() -> None:
    if subprocess.run(["systemctl", "--user", "is-active", "--quiet", GUARD], check=False).returncode == 0:
        raise RuntimeError("the guard of another run is still there")
    if busy := use():
        shutil.rmtree(HOME)
        raise RuntimeError("; ".join(busy))
    clear()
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
            put_back()
            return clear()
        except (OSError, ValueError, KeyError, RuntimeError, subprocess.SubprocessError) as error:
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
    """Puts back and clears up. False when that is done and something is not as it was all the same. The guard goes last,
    so that it is still there when this fails."""
    if not (HOME / "before").exists():
        print("the guard has put it back already", flush=True)
        good = False
    else:
        put_back()
        before = (HOME / "before").read_text()
        print(f"at the end: {cuts()}", flush=True)
        good = not (HOME / "over").exists() or before == "nothing" or spare()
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
        return 0 if end() else BACK
    {"begin": begin, "wind": wind, "guard": guard}[what]()
    return 0


if __name__ == "__main__":
    sys.exit(main())
