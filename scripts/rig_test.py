"""Runs the tests of vswitcher that need real hardware on strih-snv, from CI or by hand (vswitcher#39).

    rig_test.py card ARCHIVE    the tests that need a real card, from `cargo nextest archive`; what cuts goes on cutting

It takes the lease of the rig in vswitcher's own name, and ends before the lease does. The terms are dcontroller's:
https://github.com/zbynekdrlik/vswitcher/issues/39#issuecomment-8025888179
RIG_LEASE_TOKEN is the key of the lease; no program that is started here gets it.
Ends with 0 when the tests passed, 1 when something failed, 3 when the strih was not to be had.
"""

import argparse
import json
import os
import shutil
import subprocess
import sys
import threading
import time
import urllib.error
import urllib.request
from pathlib import Path

LEASE = os.environ.get("RIG_LEASE_AT", "http://127.0.0.1:8890")
RESTREAMER = os.environ.get("RIG_RESTREAMER_AT", "http://stream-snv.lan:8910")
THERE = "/dev/shm/vsw-rig"
CALL = ("remoteos-call", "--project", "vswitcher", "--timeout")
STRIH = "linux-strih-snv"
# On these days the crew prepares and rehearses before `event_live` says so.
EVENTS = ("2026-12-27",)
WAIT_S = 3600
ASK_S = 30
HOLD_S = 900
TEST_S = 600
BEAT_S = 25
# So much later than the gateway itself a call is given up.
GRACE_S = 15


class NotToBeHad(Exception):
    """The strih is somebody else's now: nothing was tested, and nothing is wrong with vswitcher."""


def answer(url: str, body: dict | None = None, key: str = "") -> tuple[int, dict]:
    head = {"Content-Type": "application/json"} | ({"Authorization": f"Bearer {key}"} if key else {})
    ask = urllib.request.Request(url, None if body is None else json.dumps(body).encode(), head)
    try:
        with urllib.request.urlopen(ask, timeout=10) as got:
            return got.status, json.load(got)
    except urllib.error.HTTPError as error:
        with error:
            return error.code, {"error": error.read().decode(errors="replace")[:400]}


def quiet(today: str) -> None:
    """Fails on the day of an event, while one is live, and when that cannot be read."""
    if today in EVENTS:
        raise NotToBeHad(f"{today} is the day of an event")
    try:
        live = answer(f"{RESTREAMER}/api/status")[1].get("event_live")
    except (OSError, ValueError) as error:
        raise NotToBeHad(f"whether an event is live was not read: {error}") from error
    if live is not False:
        raise NotToBeHad("an event is live" if live else "restreamer does not say whether an event is live")


class Strih:
    """The box, through the gateway of the fleet, which refuses it while another project holds the lease."""

    def __init__(self) -> None:
        self.testing: subprocess.Popen | None = None

    def run(self, command: str, timeout: float = 100) -> int:
        return subprocess.run([*CALL, str(int(timeout)), STRIH, "Shell", command], check=False,
                              timeout=timeout + GRACE_S).returncode

    def box(self, what: str, timeout: float = 100) -> int:
        """A step of rig_box.py."""
        return self.run(f"python3 -I {THERE}/rig_box.py {what}", timeout)

    def put(self, file: Path) -> None:
        subprocess.run([*CALL, "200", STRIH, "put", str(file), f"{THERE}/{file.name}"], check=True,
                       stdout=subprocess.DEVNULL, timeout=200 + GRACE_S)

    def test(self, command: str, timeout: float) -> int:
        """What `stop` can end. The program there is ended by `end` of rig_box.py."""
        self.testing = subprocess.Popen([*CALL, str(max(1, int(timeout))), STRIH, "Shell", command])
        try:
            return self.testing.wait(timeout + GRACE_S)
        except subprocess.TimeoutExpired:
            self.stop()
            print("the tests took too long", flush=True)
            return 124

    def stop(self) -> None:
        if self.testing:
            self.testing.kill()


class Lease:
    def __init__(self, key: str, run_id: str, url: str, resources: str) -> None:
        self.key, self.id, self.lost = key, "", ""
        self.wish = {"repo": "zbynekdrlik/vswitcher", "run_id": run_id, "run_url": url, "job": "load test",
                     "max_hold_s": HOLD_S, "reason": "vswitcher tests on real hardware (vswitcher#39)",
                     "resources": resources}
        self.over = threading.Event()

    def take(self) -> None:
        """Asks again with the same run, which keeps its place in the line."""
        until = time.monotonic() + WAIT_S
        while True:
            code, got = answer(f"{LEASE}/rig-lease/acquire", self.wish, self.key)
            if code == 200:
                self.id = got["lease_id"]
                return
            said = json.dumps(got)[:300]
            if code != 409 or time.monotonic() > until:
                raise NotToBeHad(f"the lease was refused ({code}): {said}")
            print(f"the strih is held: {said}", flush=True)
            time.sleep(ASK_S)

    def keep(self, strih: Strih) -> None:
        """Each good heartbeat winds the guard up. One that says the lease is gone ends the test."""
        while not self.over.wait(BEAT_S):
            try:
                code, got = answer(f"{LEASE}/rig-lease/heartbeat", {"lease_id": self.id}, self.key)
                if code == 200:
                    strih.box("wind", 20)
                    continue
            except (OSError, ValueError, subprocess.TimeoutExpired) as error:
                print(f"no heartbeat: {error}", flush=True)
                continue
            print(f"heartbeat: {code} {json.dumps(got)[:300]}", flush=True)
            if code in (404, 409):
                self.lost = f"the lease is gone ({code})"
                return strih.stop()

    def give_back(self) -> None:
        self.over.set()
        code = answer(f"{LEASE}/rig-lease/release", {"lease_id": self.id}, self.key)[0]
        print(f"the lease is given back: {code}", flush=True)


def card(strih: Strih, archive: Path, left: float) -> int:
    """The tests get a unit of their own there, so that the guard can end them."""
    nextest = shutil.which("cargo-nextest")
    if not nextest:
        raise RuntimeError("cargo-nextest is not here")
    began = time.monotonic()
    for file in (archive, Path(nextest)):
        strih.put(file)
    return strih.test(
        f"export XDG_RUNTIME_DIR=/run/user/$(id -u); cd {THERE} && chmod +x cargo-nextest && mkdir -p ws tests && "
        f"systemd-run --user --quiet --collect --wait --pipe --unit=vsw-rig-test --working-directory={THERE} "
        f"-E DISPLAY=:0 -E TMPDIR={THERE}/tests taskset -c 4-15 ./cargo-nextest nextest run "
        f"--archive-file {archive.name} --extract-to {THERE}/tests --workspace-remap {THERE}/ws -j 1 --no-fail-fast "
        f"-E 'binary(card) or test(card::)'",
        left - (time.monotonic() - began))


def hold(lease: Lease, strih: Strih, test) -> int:
    """Everything between taking the lease and giving it back. The lease goes last."""
    lease.take()
    began = time.monotonic()
    try:
        quiet(time.strftime("%F"))
        if strih.run(f"mkdir -p {THERE}", 30):
            raise NotToBeHad("the gateway does not lead to the strih")
        strih.put(Path(__file__).with_name("rig_box.py"))
        if strih.box("begin"):
            raise NotToBeHad("the strih is in use")
        threading.Thread(target=lease.keep, args=(strih,), daemon=True).start()
        try:
            result = test(TEST_S - (time.monotonic() - began))
        finally:
            ended = strih.box("end")
            if ended:
                print("What cut before was not put back. The guard on the strih goes on trying.", flush=True)
        if lease.lost:
            print(lease.lost, flush=True)
        return 1 if result or ended or lease.lost else 0
    finally:
        lease.give_back()


def main() -> int:
    ask = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ask.add_argument("what", choices=["card"])
    ask.add_argument("archive", type=Path)
    ask.add_argument("--run", default=f"vswitcher-{os.getpid()}-{int(time.time())}", help="the name of this run")
    ask.add_argument("--url", default="https://github.com/zbynekdrlik/vswitcher/issues/39", help="where it is read about")
    given = ask.parse_args()
    lease = Lease(os.environ.pop("RIG_LEASE_TOKEN").strip(), given.run, given.url, "strih-snv")
    strih = Strih()
    try:
        quiet(time.strftime("%F"))
        return hold(lease, strih, lambda left: card(strih, given.archive, left))
    except NotToBeHad as why:
        print(f"Not run: {why}", flush=True)
        return 3


if __name__ == "__main__":
    sys.exit(main())
