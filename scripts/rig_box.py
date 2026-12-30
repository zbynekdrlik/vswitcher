"""The part of rig_test.py that runs on the strih: what cuts there, the switch between OBS and vswitcher, and the guard.

    rig_box.py begin WHEN | wind WHEN | guard | use | end

`begin` writes down what cuts and starts the guard. The guard puts that back when nobody has wound it up for 90 s, so a
test that died gives the strih back while the lease of the rig is still its own (dcontroller's terms, vswitcher#39).
WHEN is the time of the last good heartbeat of the lease, in seconds since 1970: everything here counts from it.
"""

import contextlib
import fcntl
import http.client
import json
import os
import shutil
import socket
import subprocess
import sys
import time
import urllib.request
from collections.abc import Callable
from pathlib import Path

HOME = Path(os.environ.get("VSW_RIG", "/dev/shm/vsw-rig"))
# What cut before a release under test. It is there from before the switch until that cuts again, and on the disk, because the
# strih may start again meanwhile: then the installed vswitcher comes up, and HOME is empty.
NOTE = Path.home() / ".local/state/vswitcher-rig-before"
RECORDINGS = os.environ.get("VSW_RIG_RECORDINGS", "/srv/_REC/")
# OBS keeps its log open as long as it runs, and writes there when a stream or a recording begins and ends. The file of a
# recording is open in OBS or in its muxer, by the format.
LOGS = "/obs-studio/logs/"
DOES = {"Streaming": "OBS streams", "Recording": "OBS records"}
OBS = ("obs", "obs-ffmpeg-mux")
PROC = Path(os.environ.get("VSW_RIG_PROC", "/proc"))
STATUS = {"vswitcher": os.environ.get("VSW_RIG_VSWITCHER", "http://127.0.0.1:8780"),
          "obs": os.environ.get("VSW_RIG_OBS", "http://127.0.0.1:8899")}
UNWOUND_S = float(os.environ.get("VSW_RIG_UNWOUND_S", "90"))
# `end` ends with this when what cut before cuts again, and something else is wrong.
BACK = 4
# `begin` ends with this when it left everything alone.
IN_USE = 5
LOOK_S = min(5.0, UNWOUND_S / 5)
SWITCH_S = 40
# So long after the last heartbeat a step that changes something may begin. 180 s after the last good one somebody else may
# have the strih, and not before, also when the hold itself has ended: then the next heartbeat is refused (dcontroller, #39).
OURS_S = float(os.environ.get("VSW_RIG_OURS_S", 180 - SWITCH_S))
SPARE_S = float(os.environ.get("VSW_RIG_SPARE_S", "40"))
TESTS = "vsw-rig-test.service"
GUARD = "vsw-rig-guard.service"
# Not those of the intercom.
CORES = os.environ.get("VSW_RIG_CORES", "4-15")
# The program of the strih over NDI. stream-snv holds it as its spare picture, and finds it by the port. Empty is a house in
# which nobody does.
SPARE = 5961
STREAM = os.environ.get("VSW_RIG_STREAM", "stream-snv.lan")
# What can come out of a question to OBS or vswitcher when one of them does not say, or both say the same.
UNREAD = (OSError, ValueError, KeyError, RuntimeError)


def fetch(what: str | urllib.request.Request, timeout: float) -> bytes:
    try:
        with urllib.request.urlopen(what, timeout=timeout) as answer:
            return answer.read()
    except http.client.HTTPException as error:
        # A server that stops in the middle of its answer. For Python that is no OSError.
        raise OSError(f"the answer broke off: {error!r}") from error


def ask(url: str) -> dict:
    return json.loads(fetch(url, 5))


def cuts() -> str:
    """Which of the two is on: `vswitcher`, `obs` or `nothing`. Fails when one of them does not say."""
    on = [name for name, at in STATUS.items() if ask(f"{at}/api/status")["state"] == "on"]
    if len(on) > 1:
        raise RuntimeError("OBS and vswitcher both say that they are on")
    return on[0] if on else "nothing"


def seen() -> str:
    """The same, and why it was not read when it was not: none of the three then."""
    try:
        return cuts()
    except UNREAD as error:
        return f"what cuts was not read ({error})"


def on() -> set[str]:
    """Those that say that they are on. One that does not answer is not among them."""
    found = set()
    for name in STATUS:
        try:
            if ask(f"{STATUS[name]}/api/status")["state"] == "on":
                found.add(name)
        except UNREAD:
            continue
    return found


def comes(to: str, seconds: float) -> str:
    """Waits until `to` cuts, and says what cuts then or at the end."""
    until = time.monotonic() + seconds
    while (now := seen()) != to and time.monotonic() < until:
        time.sleep(0.5)
    return now


def programs(*names: str) -> list[Path]:
    """The folders in /proc. A program that ends meanwhile is none."""
    found = []
    for one in PROC.glob("[0-9]*/comm"):
        try:
            if one.read_text().strip() in names:
                found.append(one.parent)
        except OSError:
            continue
    return found


def files(program: Path) -> list[str]:
    """What a program has open. What it closes meanwhile is not open."""
    found = []
    for one in (program / "fd").iterdir():
        try:
            found.append(os.readlink(one))
        except FileNotFoundError:
            continue
    return found


def unwound() -> float:
    """How many seconds ago the last heartbeat of the lease was. When the strih has started again, whoever asks for `end`
    has the lease."""
    try:
        return time.time() - (HOME / "wound").stat().st_mtime
    except FileNotFoundError:
        return 0


def ours() -> None:
    """Fails before a step that changes something, when the strih may be somebody else's before that step has ended."""
    if (ago := unwound()) > OURS_S:
        raise RuntimeError(f"the last heartbeat was {ago:.0f} s ago, and the strih may be somebody else's")


def use() -> list[str]:
    """Why the strih must be left alone now. What cannot be read counts as in use."""
    try:
        found = cuts()
        if found == "vswitcher":
            state = ask(f"{STATUS['vswitcher']}/api/v1/state")
            if any(one["active"] for one in (state["recording"], *state["cameraRecordings"].values())):
                return ["vswitcher records"]
    except UNREAD as error:
        return [f"what cuts was not read: {error}"]
    if found != "obs":
        return []
    if not programs("obs"):
        return ["OBS is on, and its program was not found"]
    try:
        opened = [name for program in programs(*OBS) for name in files(program)]
        logs = [Path(name).read_text(errors="replace") for name in opened if LOGS in name]
    except OSError as error:
        return [f"the files of OBS were not read: {error}"]
    if not logs:
        return ["OBS is on, and its log was not found"]
    busy = [says for what, says in DOES.items()
            if any(log.rfind(f"==== {what} Start ====") > log.rfind(f"==== {what} Stop ====") for log in logs)]
    return busy or (["OBS records"] if any(name.startswith(RECORDINGS) for name in opened) else [])


def units() -> Path:
    """Where systemd takes a unit from before it looks at the installed ones. Empty after each boot."""
    return Path(os.environ["XDG_RUNTIME_DIR"]) / "systemd/user.control"


def power(name: str, state: str) -> None:
    """The switch that OBS and vswitcher have each for itself."""
    body = json.dumps({"state": state}).encode()
    fetch(urllib.request.Request(f"{STATUS[name]}/api/state", body, {"Content-Type": "application/json"}, method="PUT"), 10)


def switch(to: str) -> None:
    """Lets `to` cut, and fails when it does not say so. That one of the two does not answer stops nothing."""
    ours()
    if to == "nothing":
        for name in STATUS:
            try:
                power(name, "off")
            except OSError as error:
                # Whether it is off after all is seen below.
                print(f"{name} did not take the switch: {error}", flush=True)
    else:
        subprocess.run(["strih-cutter", to], check=True, timeout=SWITCH_S)
    if (now := comes(to, SWITCH_S)) != to:
        raise RuntimeError(f"{now}, and it should be {to}")


def systemctl(*what: str) -> None:
    ours()
    subprocess.run(["systemctl", "--user", *what], check=True, timeout=SWITCH_S)


def takes_over() -> None:
    """A release under test begins to cut after this."""
    NOTE.parent.mkdir(parents=True, exist_ok=True)
    # All of it is there or nothing, also when the disk is full: half a note would stop every run after this one.
    half = NOTE.with_name(f"{NOTE.name}.half")
    with half.open("w") as note:
        note.write((HOME / "before").read_text())
        note.flush()
        os.fsync(note.fileno())
    half.replace(NOTE)


def take_away() -> None:
    """The units of a release under test, so that the installed programs run. All of it can be done again when it broke
    off, but what may cut already is stopped only once. The target is disabled too, as it was when vswitcher did not cut:
    else it would start with the box."""
    if not (HOME / "gone").exists():
        systemctl("disable", "--now", "vswitcher.target")
        # By name: the window with the page in Poprad has such a name too, and it is not ours (mediabox).
        if files := sorted(units().glob("vswitcher-*.service")):
            systemctl("stop", *(file.name.replace("@.", "@*.") for file in files))
        for file in files:
            file.unlink()
        systemctl("daemon-reload")
        (HOME / "gone").touch()


def installed_again() -> None:
    """The installed vswitcher answers and has its icon, also while OBS cuts."""
    systemctl("start", "vswitcher-server.service")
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
    if subprocess.run(["systemctl", "--user", "start", "vswitcher-tray.service"], check=False, timeout=SWITCH_S).returncode:
        print("its icon in the bar did not start", flush=True)


def switched_off() -> list[str]:
    """The parts that are installed on this box and that its people do not want: disabled, and not started by hand. Only
    while vswitcher cuts, because with OBS all of them are disabled."""
    asked = subprocess.run(["systemctl", "--user", "list-unit-files", "--state=disabled", "--plain", "--no-legend",
                            "vswitcher-*.service"], check=False, capture_output=True, text=True)
    # Without a single one it says nothing and gives 1.
    if asked.returncode and (asked.stdout or asked.stderr):
        raise RuntimeError(f"systemd does not say what is disabled: {asked.stderr.strip()}")
    parts = [line.split()[0] for line in asked.stdout.splitlines() if "@" not in line]
    return [part for part in parts
            if subprocess.run(["systemctl", "--user", "is-active", "--quiet", part], check=False).returncode]


def fails(part: Callable[[], None]) -> Exception | None:
    try:
        return part()
    except (OSError, ValueError, subprocess.SubprocessError) as error:
        return error


def put_back() -> None:
    """What `begin` found cuts again. The guard and `end` may come at once: the second one finds it done. A run that did
    not begin to switch leaves the switch alone: whatever cuts then is the operator's."""
    with (HOME / "lock").open("w") as lock:
        fcntl.flock(lock, fcntl.LOCK_EX)
        subprocess.run(["systemctl", "--user", "stop", TESTS], check=False, capture_output=True, timeout=SWITCH_S)
        if not NOTE.exists():
            return
        before, is_installed = NOTE.read_text(), (HOME / "installed").exists()
        # The picture of the strih comes before the order in its units, so a failure there is told only at the end.
        trouble = None if is_installed else fails(take_away)
        # The installed server may take long or never answer, and OBS needs nothing of it.
        if before == "obs" and on() != {before}:
            ours()
            subprocess.run(["strih-cutter", before], check=True, timeout=SWITCH_S)
            print(f"{before} cuts again", flush=True)
        if not is_installed and not trouble:
            trouble = fails(installed_again)
        if on() != {before} - {"nothing"}:
            switch(before)
            print(f"{before} cuts again", flush=True)
        if trouble:
            raise RuntimeError(f"the installed vswitcher is not back: {trouble}")
        NOTE.unlink()


def clear() -> None:
    """Nothing of a run stays in the memory of the strih, and nothing of it gets into the next one."""
    for one in HOME.iterdir():
        if one.name != Path(__file__).name:
            shutil.rmtree(one) if one.is_dir() else one.unlink()


def begin(when: float) -> int:
    if subprocess.run(["systemctl", "--user", "is-active", "--quiet", GUARD], check=False).returncode == 0:
        print("the guard of another run is still there", flush=True)
        return IN_USE
    busy = use()
    if NOTE.exists() and (owed := NOTE.read_text()) != (now := seen()):
        # Since then the people may have chosen for themselves, so it is for them to say.
        busy.append(f"another run has not put back what cut before: {owed}. Now: {now}. Let {owed} cut with strih-cutter, then "
                    "the next run clears up")
    if busy:
        print("; ".join(busy), flush=True)
        if not NOTE.exists():
            clear()
        return IN_USE
    if NOTE.exists():
        # What had to cut cuts, but the units of that other run may still lie there.
        wound(when)
        put_back()
    clear()
    (HOME / "before").write_text(before := cuts())
    (HOME / "off").write_text("\n".join(switched_off() if before == "vswitcher" else []))
    with contextlib.suppress(OSError, subprocess.SubprocessError):
        if STREAM and not holds():
            (HOME / "no-spare").touch()
            print("stream-snv does not take the program as its spare picture now, so nobody waits for it at the end", flush=True)
    wound(when)
    subprocess.run(["systemd-run", "--user", "--quiet", "--collect", f"--unit={GUARD}", f"--property=CPUAffinity={CORES}",
                    sys.executable, "-I", str(Path(__file__).resolve()), "guard"], check=True)
    print(f"{before} cuts, the guard runs", flush=True)
    return 0


def wound(when: float) -> None:
    (HOME / "wound").touch()
    # The clock of whoever asks may be ahead.
    os.utime(HOME / "wound", (min(when, time.time()),) * 2)


def wind(when: float) -> int:
    if not (HOME / "before").exists():
        print("there is no guard to wind up", flush=True)
        return 1
    wound(when)
    return 0


def guard() -> None:
    while unwound() < UNWOUND_S:
        time.sleep(LOOK_S)
    print(f"nobody wound it up for {UNWOUND_S:.0f} s", flush=True)
    while unwound() < OURS_S:
        try:
            put_back()
            return clear()
        except Exception as error:  # noqa: BLE001 -- whatever it is: after this program nobody puts anything back
            print(f"not put back yet: {error!r}", flush=True)
            time.sleep(LOOK_S)
    # What cuts now may need the files here. The note stays too, and the next `begin` says it.
    print("not put back, and the strih may be somebody else's now", flush=True)


def holds() -> bool:
    """Whether stream-snv takes the program of the strih as its spare picture now."""
    stream = socket.gethostbyname(STREAM)
    lines = subprocess.run(["ss", "-Htn", "state", "established", f"sport = :{SPARE}"], check=True,
                           capture_output=True, text=True).stdout.splitlines()
    return any(line.split()[-1].startswith((f"{stream}:", f"[::ffff:{stream}]:")) for line in lines)


def spare() -> bool:
    """Whether stream-snv has the program of the strih as its spare picture again (camera-box, vswitcher#39). When that
    cannot be read it is not so, but what cut before is back. Nobody waits for it when it was not so at the beginning:
    streamer, in the place of OBS there, takes none."""
    if not STREAM or (HOME / "no-spare").exists():
        return True
    until, why = time.monotonic() + SPARE_S, ""
    while time.monotonic() < until:
        try:
            why = ""
            if holds():
                return True
        except (OSError, subprocess.SubprocessError) as error:
            why = f" ({error})"
        time.sleep(1)
    print(f"`Zaloha kamera` of stream-snv is not connected to port {SPARE}{why}", flush=True)
    return False


def end() -> bool:
    """Puts back and clears up. False when that is done and something is not as it was all the same. The guard goes last,
    so that it is still there when this fails. Asked again, because nobody heard the answer, it says the same."""
    ended = HOME / "ended"
    if ended.exists():
        return ended.read_text() == "good"
    over = NOTE.exists()
    if not over and not (HOME / "before").exists():
        print("the guard has put it back already", flush=True)
        good = False
    else:
        before = (NOTE if over else HOME / "before").read_text()
        put_back()
        now = comes(before, 10)
        print(f"at the end: {now}", flush=True)
        if now != before:
            print(f"{before} cut at the beginning, and somebody else has changed that", flush=True)
        good = now == before and (not over or before == "nothing" or spare())
    subprocess.run(["systemctl", "--user", "stop", GUARD], check=False, capture_output=True)
    clear()
    ended.write_text("good" if good else "bad")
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
    if what == "guard":
        guard()
        return 0
    return {"begin": begin, "wind": wind}[what](float(sys.argv[2]))


if __name__ == "__main__":
    sys.exit(main())
