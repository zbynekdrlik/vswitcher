"""A release of vswitcher in the place of OBS on the strih, seen from outside: its API, its files and its journal.

    rig_release.py over ARCHIVE    unpacks it, lets its programs run in the place of the installed ones, and lets it cut
    rig_release.py look            looks at everything, and kills each part once

Nothing is installed: the units of the release lie where systemd takes them before the installed ones and where they are
gone after a boot, and rig_box.py takes them away again. The settings of the box are a copy.
"""

import base64
import contextlib
import itertools
import json
import math
import os
import re
import shutil
import socket
import subprocess
import sys
import threading
import time
import urllib.error
import urllib.request
from functools import partial
from pathlib import Path
from urllib.parse import urlsplit

sys.path.insert(0, str(Path(__file__).resolve().parent))
from rig_box import (
    HOME,
    NOTE,
    STATUS,
    ask,
    cuts,
    switch,
    takes_over,
    units,
    use,
)

AT = STATUS["vswitcher"]
PARTS = ("vswitcher-live", "vswitcher-media", "vswitcher-pages", "vswitcher-view", "vswitcher-server", "vswitcher-engine")
FOLDERS = {"%h/.local/lib/vswitcher/": f"{HOME}/release/", "%h/.local/state/vswitcher-pages": f"{HOME}/pages",
           "%h/.local/state/vswitcher/": f"{HOME}/state/", "${FOLDER}": f"{HOME}/recordings"}
# The recordings of the test go into the memory of the box, where there is no room for hours of the program, and then no camera
# would be recorded. `media.env` of the box counts more than `Environment=` of a unit, and this counts more than both.
SMALL = {"ExecStart=%h/.local/lib/vswitcher/bin/vswitcher-media ":
         "ExecStart=/usr/bin/env VSWITCHER_PROGRAM_HOURS=0 %h/.local/lib/vswitcher/bin/vswitcher-media "}
COMES_S = 30
# What the engine writes for a slot that the card did not make, and when it has no card at all.
BY_PROCESSOR = ("is made by the processor", "the processor makes the program")
SLOT_S = 1 / 30
# So many live pictures at least come to a page in its first 2 s, of 60: the card has to begin with them first.
SEEN = 30
# So many different cameras the server gives at once.
AT_ONCE = 3
# So many outputs without a screen and so many sources that are off are tried, for so long. With 1.13.1 each pair of them
# met in the driver of the card every one to four minutes, and a picture was left out (#132).
OFF = 3
OFF_S = 60
# The longest picture of a whole service in Poprad took 20 ms.
SLOW_MS = 25
# Bits a second of a line that carries the smallest stream and no other.
NARROW = 8_000_000
PIXELS = 1920 * 1080
# What the journal of the engine says every five seconds of what comes and goes over JPEG XS.
COMES = re.compile(r"(\w+): jxs recv: fps=([\d.]+) .* mbps=([\d.]+) ")
GOES = re.compile(r"jxs send: fps=[\d.]+ bpp=(\d+) ")


def moved(unit: str) -> str:
    """A unit of the release with the folders of this test in the place of the installed ones."""
    for installed, here in (SMALL | FOLDERS).items():
        unit = unit.replace(installed, here)
    return unit


def said(state: dict, cameras: list[dict]) -> list[str]:
    """What is not as it has to be while everything runs. What has no address is not wanted. A camera that the settings have
    and that is switched off is bad too: without it a green test would say less than it seems to."""
    bad = [f"{one['camera']} is {one['signal']}" for one in cameras if one["signal"] != "ok"]
    bad += [f"{one['id']} is {one['signal']}" for one in state["sources"] if one.get("address") and one["signal"] != "ok"]
    bad += [f"NDI {one['name']} is {one['signal']}" for one in state["ndi"].values() if one["on"] and one["signal"] != "ok"]
    if state["sound"]["signal"] != "ok":
        bad.append(f"the sound is {state['sound']['signal']}")
    return bad + [one["text"] for one in state["alerts"]]


def lost(before: dict, after: dict, seconds: float) -> list[str]:
    """What went missing in between, by the counts of vswitcher."""
    bad = []
    for name, then in before["cameras"].items():
        now = after["cameras"][name]
        # A camera over NDI has not all of the counts, and need not send 30 pictures a second: then some are shown twice.
        kept = ("lost", "damaged", "repeated") if now["way"] == "jpeg-xs" else ("lost", "damaged")
        bad += [f"{name}: {key} {then[key]} -> {now[key]}" for key in kept if now.get(key) != then.get(key)]
        came = now["received"] - then["received"]
        if now["way"] == "jpeg-xs" and came < (seconds - 1) / SLOT_S:
            bad.append(f"{name}: only {came} pictures in {seconds:.0f} s")
    bad += [f"sound: {key} {before['sound'][key]} -> {after['sound'][key]}" for key in ("lost", "gaps", "underruns")
            if before["sound"][key] != after["sound"][key]]
    if before["missed"] != after["missed"]:
        bad.append(f"the program missed {after['missed'] - before['missed']} slots")
    return bad


def untold(told: dict, cameras: list[str], missed: int) -> list[str]:
    """What the operator does not get to know about how vswitcher keeps up, though it can be read on a strih."""
    known = ("clockLocked", "cardPercent", "cardCelsius", "processorPercent", "processorCelsius", "memoryPercent")
    bad = [f"no {key}" for key in known if key not in told["computer"]]
    reserves = {one["camera"]: one.get("reserveMs") for one in told["cameras"]}
    bad += [f"no reserve of {camera}" for camera in cameras if reserves.get(camera) is None]
    if not any(one["longestMs"] > 0 for one in told["seconds"]):
        bad.append("no time of a picture")
    if told["missed"] != missed:
        bad.append(f"{told['missed']} missed slots, and the state says {missed}")
    return bad


def qualities(engine: str) -> dict[str, list[int]]:
    """In how many bits a pixel each stream went, the newest at the end, as the journal has it."""
    found: dict[str, list[int]] = {}
    for line in engine.splitlines():
        if (comes := COMES.search(line)) and float(comes[2]) > 20:
            found.setdefault(comes[1], []).append(round(float(comes[3]) * 1e6 / float(comes[2]) / PIXELS))
        elif goes := GOES.search(line):
            found.setdefault("stream", []).append(int(goes[1]))
    return found


def ungraded(told: dict, engine: str) -> list[str]:
    """The streams whose quality is told in another way than in the journal. One of the last two there has to be it."""
    says = {one["camera"]: one.get("quality") for one in told["cameras"]} | {"stream": told["stream"].get("quality")}
    says = {name: quality and quality["bitsPerPixel"] for name, quality in says.items()}
    written = {name: bits[-2:] for name, bits in qualities(engine).items()}
    missing = [f"the journal says nothing of {name}" for name in says if name not in written and (says[name] or name == "stream")]
    return missing + [f"{name}: told {says.get(name)}, written {bits}" for name, bits in written.items() if says.get(name) not in bits]


def holes(pictures: list[float], sound: list[float], seconds: float) -> list[str]:
    """What is wrong with a recording, from the times in it."""
    if not pictures or not sound:
        return ["it has no picture" if not pictures else "it has no sound"]
    pictures = sorted(pictures)
    bad = [f"a hole of {b - a:.3f} s at {a:.3f}" for a, b in itertools.pairwise(pictures) if b - a > 1.5 * SLOT_S]
    if pictures[-1] - pictures[0] < seconds - 1:
        bad.append(f"it is only {pictures[-1] - pictures[0]:.1f} s long")
    if abs(max(sound) - pictures[-1]) > 0.5:
        bad.append(f"the picture ends at {pictures[-1]:.2f} and the sound at {max(sound):.2f}")
    return bad


def post(command: str, body: dict, method: str = "POST") -> None:
    urllib.request.urlopen(urllib.request.Request(f"{AT}/api/v1/{command}", json.dumps(body).encode(),
                                                  {"Content-Type": "application/json"}, method=method), timeout=5).close()


def state() -> dict:
    return ask(f"{AT}/api/v1/state")


def counts() -> dict:
    return {"cameras": {one["camera"]: one for one in ask(f"{AT}/api/v1/cameras")}, "sound": ask(f"{AT}/api/v1/sound"),
            "missed": state()["health"]["missed"]}


def wait(what, seconds: float = COMES_S) -> list[str]:
    """Until `what` finds nothing bad, or what it still finds at the end."""
    until = time.monotonic() + seconds
    while True:
        try:
            bad = what()
        except (OSError, ValueError, KeyError) as error:
            bad = [f"it does not answer: {error}"]
        if not bad or time.monotonic() > until:
            return bad
        time.sleep(0.5)


class Page:
    """Takes a live picture as a browser does, the multiview or a camera, and counts what comes. With `line` it reads only
    so many bits a second, as a phone far away does, and soon gets the stream in fewer bits."""

    def __init__(self, at: str, line: int | None = None, picture: str = "views/multiview") -> None:
        self.rate = line
        # When each picture was there.
        self.pictures: list[float] = []
        host = urlsplit(at)
        self.line = socket.create_connection((host.hostname, host.port), timeout=5)
        key = base64.b64encode(os.urandom(16)).decode()
        self.line.sendall((f"GET /api/v1/{picture}/live HTTP/1.1\r\nHost: {host.netloc}\r\nConnection: Upgrade\r\n"
                           f"Upgrade: websocket\r\nSec-WebSocket-Version: 13\r\nSec-WebSocket-Key: {key}\r\n\r\n").encode())
        # Without a word at the beginning the server takes it for a page that never answers, and spares it nothing.
        self.seen(0)
        self.reader = threading.Thread(target=self.take, daemon=True)
        self.reader.start()

    def seen(self, number: int) -> None:
        """This picture has arrived (`Ask::Seen` of wstack-view)."""
        word = b"S" + number.to_bytes(8, "little")
        # A page has to mask its words, and a mask of nothing is one.
        self.line.sendall(bytes([0x82, 0x80 | len(word), 0, 0, 0, 0]) + word)

    def read(self, count: int) -> bytes:
        parts = []
        while count:
            some = self.line.recv(min(count, 1 << 14))
            if not some:
                raise ConnectionError("it is closed")
            count -= len(some)
            parts.append(some)
            if self.rate:
                time.sleep(len(some) * 8 / self.rate)
        return b"".join(parts)

    def take(self) -> None:
        with contextlib.suppress(OSError):
            head = b""
            while not head.endswith(b"\r\n\r\n"):
                head += self.read(1)
            while True:
                length = self.read(2)[1]
                if length > 125:
                    length = int.from_bytes(self.read(2 if length == 126 else 8), "big")
                word = self.read(length)
                if word[:1] == b"\x01":
                    self.pictures.append(time.monotonic())
                    self.seen(int.from_bytes(word[8:16], "little"))

    def lately(self) -> int:
        """How many pictures came in the last two seconds."""
        return sum(at > time.monotonic() - 2 for at in self.pictures)

    def close(self) -> int:
        """How many pictures came."""
        with contextlib.suppress(OSError):
            self.line.shutdown(socket.SHUT_RDWR)
        self.reader.join(5)
        self.line.close()
        return len(self.pictures)


def unseen(*pictures: str) -> list[str]:
    """What is bad when somebody opens the page: nothing when each of these pictures comes."""
    pages = {picture: Page(AT, picture=picture) for picture in pictures}
    time.sleep(2)
    came = {picture: page.close() for picture, page in pages.items()}
    return [f"only {count} pictures of {picture} in 2 s" for picture, count in came.items() if count < SEEN]


def turns(cameras: list[str]) -> list[list[str]]:
    """The live pictures of all cameras, as many of them together as the server gives."""
    pictures = [f"cameras/{camera}" for camera in cameras]
    return [pictures[n:n + AT_ONCE] for n in range(0, len(pictures), AT_ONCE)]


def pid(unit: str) -> str:
    """The number of its program, 0 when it does not run."""
    return subprocess.run(["systemctl", "--user", "show", "--property=MainPID", "--value", unit], check=True,
                          capture_output=True, text=True).stdout.strip()


def outputs() -> list[str]:
    """The screens of this box, each with a unit of its own."""
    lines = subprocess.run(["systemctl", "--user", "list-units", "--plain", "--no-legend", "vswitcher-output@*"], check=True,
                           capture_output=True, text=True).stdout.splitlines()
    return [line.split()[0] for line in lines]


def missed() -> int | None:
    """The slots without a program since the engine began. `None` when nobody says it."""
    try:
        return counts()["missed"]
    except (OSError, ValueError, KeyError):
        return None


def longest(seconds: float) -> float | None:
    """What the longest picture of the last seconds took, in ms, of a minute at most. `None` when nobody says it."""
    # The last second that is told may have ended a second ago.
    try:
        told = ask(f"{AT}/api/v1/performance")["seconds"]
        return max(one["longestMs"] for one in told[-math.ceil(seconds) - 1:])
    except (OSError, ValueError, KeyError):
        return None


def kill(part: str, as_before) -> list[str]:
    """What is bad after a part was killed. The API says nothing of the window and of the screens, so systemd is asked."""
    killed, before = pid(part), missed()
    subprocess.run(["systemctl", "--user", "kill", "--signal=KILL", part], check=True)
    # For 3 s vswitcher goes on saying what the recorder said last.
    time.sleep(4)
    bad = wait(lambda: as_before() + ([f"{part} does not run"] if pid(part) in ("0", killed) else []))
    again = pid(part)
    time.sleep(3)
    if pid(part) != again:
        bad = [*bad, f"{part} does not stay"]
    # The engine counts from the beginning again.
    if part != "vswitcher-engine.service" and (after := missed()) != before:
        bad = [*bad, f"slots without a program: {before} before, {after} after"]
    return bad


def unused(xrandr: str, units: list[str]) -> list[str]:
    """The connectors without a screen, by what `xrandr` says. It says so of one that vswitcher has taken too. One that has a
    place on the desktop is the operator's: its screen is only off, and whoever takes it does not give the place back."""
    taken = {unit.removeprefix("vswitcher-output@").removesuffix(".service") for unit in units}
    found = [line.split()[0] for line in xrandr.splitlines() if " disconnected" in line and not re.search(r"\d+x\d+\+", line)]
    return [connector for connector in found if connector not in taken]


def beside_nothing() -> list[str]:
    """What is bad while outputs without a screen and sources that are off go on trying: the program must not wait for them."""
    sources = [f"nobody-{number}" for number in range(OFF)]
    desktop = subprocess.run(["xrandr", "--current"], check=True, capture_output=True, text=True,
                             env={**os.environ, "DISPLAY": ":0"}).stdout
    screens = [f"vswitcher-output@{connector}.service" for connector in unused(desktop, outputs())[:OFF]]
    if not screens:
        return ["there is no connector without a screen"]
    before, made = missed(), []
    try:
        for source in sources:
            post(f"sources/{source}", {"kind": "ndi", "name": source, "address": source}, "PUT")
            made.append(source)
        subprocess.run(["systemctl", "--user", "start", *screens], check=True)
        time.sleep(OFF_S)
        after, took = missed(), longest(OFF_S)
    except urllib.error.HTTPError as error:
        return [f"a source that is off is refused: {error}"]
    finally:
        subprocess.run(["systemctl", "--user", "stop", *screens], check=True)
        for source in made:
            post(f"sources/{source}", {}, "DELETE")
    print(f"beside {len(screens)} outputs without a screen and {len(sources)} sources that are off the longest picture took "
          f"{took} ms", flush=True)
    bad = [] if before is not None and after == before else [f"slots without a program: {before} before, {after} after"]
    return bad + ([] if took is not None and took <= SLOW_MS else [f"the longest picture took {took} ms"])


def packets(file: Path, stream: str) -> list[float]:
    text = subprocess.run(["ffprobe", "-v", "error", "-select_streams", stream, "-show_entries", "packet=pts_time", "-of",
                           "csv=p=0", str(file)], check=True, capture_output=True, text=True).stdout
    return [float(line.strip(",")) for line in text.split() if line.strip(",") not in ("", "N/A")]


class Report:
    def __init__(self) -> None:
        self.failed = 0

    def __call__(self, what: str, bad: list[str]) -> None:
        self.failed += bool(bad)
        print(f"{'BAD ' if bad else 'ok  '} {what}" + "".join(f"\n       {one}" for one in bad[:12]), flush=True)


def not_by_the_card(pages: str) -> list[str]:
    """What is wrong with the way in which the pages are drawn, by the journal of `vswitcher-pages` (`card.rs`)."""
    offered = [line for line in pages.splitlines() if " is offered, drawn by " in line]
    if not offered:
        return ["no page was offered"]
    return [line for line in offered if not line.endswith("drawn by the card")]


def place(process: str) -> str:
    """Where systemd has a program."""
    try:
        return Path(f"/proc/{process}/cgroup").read_text()
    except (FileNotFoundError, ProcessLookupError):  # the second when it ends while it is read
        return "no place, it does not run"


def not_in_its_service(unit: str, cgroup: str) -> list[str]:
    """Where a program is instead. Its log is then not found by the name of its unit (vstack#218)."""
    return [] if cgroup.strip().endswith(f"/{unit}") else [f"{unit} is in {cgroup.strip()}"]


def journal(unit: str, since: float) -> str:
    return subprocess.run(["journalctl", "--user", "-u", unit, "--since", f"@{since:.0f}", "--no-pager", "-o", "cat"],
                          check=True, capture_output=True, text=True).stdout


def tried() -> list[str]:
    """The units of the release without what is off on this box, as `begin` found it."""
    off = (HOME / "off").read_text().split()
    return [unit for part in PARTS if (unit := f"{part}.service") not in off]


def over(archive: Path) -> None:
    release, box = HOME / "release", Path.home() / ".local/state/vswitcher/vswitcher.json"
    for folder in (release, HOME / "state", HOME / "recordings", HOME / "pages", units()):
        folder.mkdir(parents=True, exist_ok=True)
    subprocess.run(["tar", "--extract", "--file", str(archive), "--directory", str(release), "--strip-components=1"], check=True)
    subprocess.run(["sha256sum", "--check", "--strict", "--quiet", "SHA256SUMS"], cwd=release, check=True)
    stored = json.loads(box.read_text())
    # The people may have chosen their own buttons for the page. The test presses the usual ones.
    stored["settings"]["buttons"] = []
    (HOME / "state/vswitcher.json").write_text(json.dumps(stored))
    # The colours of the own LUTs are beside the settings. A LUT without them raises an alert.
    if (luts := box.with_suffix(".luts")).is_dir():
        shutil.copytree(luts, HOME / "state/vswitcher.luts", dirs_exist_ok=True)
    # Read again right before the switch: somebody may have begun to record since `begin`, or have switched.
    if busy := use():
        raise RuntimeError("; ".join(busy))
    if (now := cuts()) != (before := (HOME / "before").read_text()):
        raise RuntimeError(f"somebody else has switched meanwhile: {before} cut, and now {now}")
    takes_over()
    for unit in (*tried(), "vswitcher-output@.service"):
        (units() / unit).write_text(moved((release / f"systemd/{unit}").read_text()))
    subprocess.run(["systemctl", "--user", "daemon-reload"], check=True)
    # When the installed vswitcher cuts, its programs would go on under the units of the release.
    parts = [f"{part}.service" for part in PARTS]
    subprocess.run(["systemctl", "--user", "stop", "vswitcher.target", *parts, "vswitcher-output@*.service"], check=True)
    subprocess.run(["systemctl", "--user", "start", "vswitcher-server.service"], check=True)
    if bad := wait(lambda: [] if ask(f"{AT}/api/status") else ["nothing"]):
        raise RuntimeError(bad[0])
    switch("vswitcher")
    # The target begins only what is installed and enabled on the box, and a part can be new in the release.
    subprocess.run(["systemctl", "--user", "start", *tried()], check=True)


def look() -> int:
    began, report = NOTE.stat().st_mtime, Report()
    version = next(HOME.glob("vswitcher-v*-linux-amd64.tar.zst")).name.split("-")[1].removeprefix("v")
    runs = ask(f"{AT}/api/status")["version"]
    report(f"version {version} runs", [] if runs == version else [f"{runs} runs"])

    def everything() -> list[str]:
        return said(state(), ask(f"{AT}/api/v1/cameras"))

    bad = wait(everything)
    report("cameras, pages, NDI, the sound and the outputs are there", bad)
    # In a dark house too: it needs nothing that is on.
    report("what has nothing to show costs the program nothing", beside_nothing())
    if bad:
        print("The rest needs all of them: switch on what is missing, or take it out of the settings.", flush=True)
        return 1
    cameras = [one["camera"] for one in ask(f"{AT}/api/v1/cameras")]

    time.sleep(3)
    before, start = counts(), time.monotonic()
    # Somebody looks at as many cameras as the server gives when the recording begins. A card has only so many encoders,
    # and the recording goes first.
    every = {picture: Page(AT, picture=picture) for picture in ("views/multiview", *turns(cameras)[0])}
    time.sleep(3)
    print(f"before a recording they got {[page.lately() for page in every.values()]} of 60 pictures in 2 s, and the "
          f"longest picture since they came took {longest(time.monotonic() - start)} ms", flush=True)
    begun = time.monotonic()
    post("recording", {"active": True})
    post(f"recording/{cameras[0]}", {"active": True})
    time.sleep(5)
    seen = {picture: page.lately() for picture, page in every.items()}
    report(f"{len(seen)} pages with a picture each got {list(seen.values())} of 60 during a recording",
           [f"only {count} of {picture}" for picture, count in seen.items() if count < 55])
    for page in every.values():
        page.close()
    zooms = {one["id"]: one.get("zoom", 100) for one in state()["sources"]}
    watching: list[Page] = []
    came: list[int] = []
    narrow: list[int] = []
    others: list[int] = []
    for n, camera in enumerate(cameras * 2):
        # Three pages with a live picture come, one after another, and go together. Then the card has nothing to encode
        # for them, and begins anew. The first of them has a narrow line, for which the card encodes a second time. The
        # third shows a camera, another one each time.
        if n % 4 == 0:
            watching.append(Page(AT, NARROW))
        elif n % 4 == 1:
            watching.append(Page(AT))
        elif n % 4 == 2:
            watching.append(Page(AT, picture=f"cameras/{cameras[n // 4 % len(cameras)]}"))
        else:
            narrow.append(watching[0].lately())
            others += [page.lately() for page in watching[1:]]
            came += [page.close() for page in watching]
            watching.clear()
        post("program", {"source": camera, "kind": "cut"})
        post("cg/presenter", {"on": True})
        time.sleep(1.5)
        # On air it becomes larger, from the size as it came, and the second time as large as before.
        post(f"sources/{camera}", {"zoom": 100}, "PUT")
        time.sleep(0.5)
        post(f"sources/{camera}", {"zoom": 105 if n < len(cameras) else zooms[camera]}, "PUT")
        post("preview", {"source": "moderatori"})
        post("take", {"kind": "fade", "durationMs": 500})
        post("cg/presenter", {"on": False})
        time.sleep(1.5)
    others += [page.lately() for page in watching[1:]]
    came += [page.close() for page in watching]
    length, recorded = time.monotonic() - start, time.monotonic() - begun
    files = [state()["recording"]["file"], state()["cameraRecordings"][cameras[0]]["file"]]
    post("recording", {"active": False})
    post(f"recording/{cameras[0]}", {"active": False})
    report(f"nothing is lost in {length:.0f} s of cuts, fades and CG", lost(before, counts(), length))
    report(f"a live picture came to each of {len(came)} pages meanwhile", [f"only {one}" for one in came if one < SEEN])
    report(f"{len(others)} of them got {others} of 60 pictures in their last 2 s",
           [f"only {one} pictures" for one in others if one < 55])
    # The picture itself is as large as before, so the journal is asked which stream it is.
    bad = [f"only {one} pictures in the last 2 s" for one in narrow if one < 45]
    if "a page gets another stream" not in journal("vswitcher-server", began):
        bad.append("none of them got the stream in fewer bits")
    report(f"{len(narrow)} pages with a narrow line got {narrow} of them", bad)
    told = ask(f"{AT}/api/v1/performance")
    print(f"it keeps up like this: {told['seconds'][-10:]}, {told['cameras']}, {told['stream']}, "
          f"{told['computer']}", flush=True)
    report("it is told whether vswitcher keeps up", untold(told, cameras, counts()["missed"]))
    # The journal has the mean of five seconds, so for a moment after a change the two may differ.
    report("the quality of each stream is the one in the journal",
           wait(lambda: ungraded(ask(f"{AT}/api/v1/performance"), journal("vswitcher-engine", began))))
    time.sleep(3)
    for name in files:
        file = HOME / "recordings" / name
        report(f"the recording {name}", holes(packets(file, "v:0"), packets(file, "a:0"), recorded))

    post("program", {"source": cameras[-1], "kind": "cut"})
    time.sleep(1)
    shown = {key: state()[key] for key in ("program", "preview", "cg", "moderatori")}

    def as_before() -> list[str]:
        now = state()
        return everything() + [f"{key} is {now[key]}" for key in shown if now[key] != shown[key]]

    for part in (*outputs(), *tried()):
        start = time.monotonic()
        report(f"{part} was killed and everything is there again", kill(part, as_before))
        # Also what was nearly a slot without a program is to be seen.
        print(f"       the longest picture meanwhile took {longest(time.monotonic() - start)} ms", flush=True)

    report("the live multiview and each camera are there again",
           [bad for pictures in turns(cameras) for bad in wait(partial(unseen, "views/multiview", *pictures))])

    engine, pages = journal("vswitcher-engine", began), journal("vswitcher-pages", began)
    report("the card made every picture", [line for line in engine.splitlines() if any(one in line for one in BY_PROCESSOR)])
    report("the pages are drawn on the card", not_by_the_card(pages))
    report("each program is in its own service",
           [bad for unit in (*outputs(), *tried()) for bad in not_in_its_service(unit, place(pid(unit)))])
    print(f"{report.failed} of the looks were bad" if report.failed else "all of it is good", flush=True)
    return 1 if report.failed else 0


def main() -> int:
    os.environ.setdefault("XDG_RUNTIME_DIR", f"/run/user/{os.getuid()}")
    if sys.argv[1] == "over":
        over(Path(sys.argv[2]))
        return 0
    return look()


if __name__ == "__main__":
    sys.exit(main())
