"""Runs the tests of vswitcher that need real hardware on a strih, from CI or by hand (vswitcher#39).

    rig_test.py card ARCHIVE       the tests that need a real card, from `pack-tests.sh`; what cuts goes on cutting
    rig_test.py release ARCHIVE    a release from `pack.sh` in the place of OBS (rig_release.py)

It takes the lease of the rig in vswitcher's own name, and ends before the lease does. The terms are dcontroller's and
camera-box's: https://github.com/zbynekdrlik/vswitcher/issues/39#issuecomment-8025888179 and -8025933468
With `--at pp` it is strih-pp: https://github.com/zbynekdrlik/dcontroller/issues/347#issuecomment-8126483335
RIG_LEASE_TOKEN is the key of the lease; no program that is started here gets it.
Ends with 0 when the tests passed, 1 when something failed, 3 when the strih was not to be had.
"""

import argparse
import contextlib
import datetime
import http.client
import json
import os
import shutil
import signal
import subprocess
import sys
import threading
import time
import urllib.error
import urllib.request
from dataclasses import dataclass
from pathlib import Path
from zoneinfo import ZoneInfo

LEASE = os.environ.get("RIG_LEASE_AT", "http://127.0.0.1:8890")
# dcontroller's plan of the events. The house that is asked answers for itself.
PLAN = os.environ.get("RIG_PLAN_AT", "https://dcontroller.newlevel.media/api/events")
ZONE = ZoneInfo("Europe/Bratislava")
THERE = "/dev/shm/vsw-rig"
CALL = ("remoteos-call", "--project", "vswitcher", "--timeout")
WAIT_S = 3600
ASK_S = 30
HOLD_S = 900
TEST_S = 600
BEAT_S = 25
# The guard on the strih puts back what cut before when nobody has wound it up for 90 s. Before that, nothing drives the
# strih from here any more: it would press the buttons of what is on air for real.
UNWOUND_S = 75
# The longest that a release takes to begin to cut, that the look at it takes, and the browsers. With less left it does not
# begin to cut. The browsers have also what the others leave: they are slow when the computer here has much to do.
OVER_S, LOOK_S, PRESS_S = 200, 180, 100
# So long the lease is offered back to a server that does not answer. Then it ends by itself.
GIVE_BACK_S = 60
# So much later than the gateway itself a call is given up.
GRACE_S = 15
# The longest that rig_box.py can take to put everything back, and what it ends with when only a smaller thing is wrong.
END_S = 280
BACK = 4
# What it ends with when it found the strih in use and did nothing.
IN_USE = 5
ENDS = (signal.SIGINT, signal.SIGTERM, signal.SIGHUP)
E2E = Path(__file__).resolve().parent.parent / "e2e"
CRATES = E2E.parent / "crates"
LOOK = f"python3 -I {THERE}/rig_release.py look"


@dataclass(frozen=True)
class Venue:
    """What is true of one strih only."""

    strih: str
    # The computer that receives its program.
    stream: str
    # Says there whether an event is live.
    restreamer: str
    # The page of vswitcher, for the browsers here.
    page: str
    # Those that a test may use. The intercom has others for itself.
    cores: str
    # Its events of every week, as the plan has them. They hold also when the plan has lost one: camera-box's second lock.
    weekly: dict[str, list[dict]]
    # How curl gets to the dcontroller of that house, when its name leads to the other one here.
    to_plan: tuple[str, ...] = ()
    # What rig_box.py has to know there, when it is not as on strih-snv.
    box: str = ""


# Only what the plan does not have is said with it.
KNOWN = " (every week, by rig_test.py)"
SUNDAY = [{"from": "08:00", "to": "13:00", "name": f"Sunday service{KNOWN}"}]
VENUES = {
    "snv": Venue("strih-snv", "stream-snv", "http://stream-snv.lan:8910", "http://strih.lan:8780", "4-15",
                 {"thursday": [{"from": "17:00", "to": "21:00", "name": f"Thursday service{KNOWN}"}], "sunday": SUNDAY}),
    # The two halves of a core are 0 and 8 there. Its stream computer has no spare picture from the strih.
    "pp": Venue("strih-pp", "stream-pp", "http://10.76.8.204:8910", "http://10.76.8.202:8780", "2-7,10-15",
                {"wednesday": [{"from": "17:00", "to": "21:00", "name": f"Wednesday service{KNOWN}"}], "sunday": SUNDAY},
                ("--resolve", "dcontroller.newlevel.media:443:10.76.8.205"), "VSW_RIG_CORES=2-7,10-15 VSW_RIG_STREAM= "),
}


class NotToBeHad(Exception):
    """The strih is somebody else's now: nothing was tested, and nothing is wrong with vswitcher."""


def say(what: str) -> None:
    """Also when the terminal is closed meanwhile, which must not break off the way back."""
    with contextlib.suppress(OSError):
        print(what, flush=True)


def answer(url: str, body: dict | None = None, key: str = "") -> tuple[int, dict]:
    head = {"Content-Type": "application/json"} | ({"Authorization": f"Bearer {key}"} if key else {})
    ask = urllib.request.Request(url, None if body is None else json.dumps(body).encode(), head)
    try:
        try:
            with urllib.request.urlopen(ask, timeout=10) as got:
                return got.status, json.load(got)
        except urllib.error.HTTPError as error:
            with error:
                return error.code, {"error": error.read().decode(errors="replace")[:400]}
    except http.client.HTTPException as error:
        # A server that stops in the middle of its answer, good or bad. For Python that is no OSError.
        raise OSError(f"the answer broke off: {error!r}") from error


@dataclass(frozen=True)
class Kept:
    """How long the strih is kept for the events of one day."""

    since: datetime.datetime
    until: datetime.datetime
    what: str


def service(at: datetime.datetime, days: list[Kept]) -> str:
    """Which event the strih is kept for then, or nothing."""
    return next((f"{at:%A %H:%M} belongs to an event: {day.what}" for day in days if day.since <= at < day.until), "")


def of_day(day: datetime.date, events: list[dict], own: bool) -> Kept:
    """Also the time between two events is the crew's. While one is prepared, `event_live` comes too late."""
    times = []
    for event in events:
        start, end = (datetime.datetime.combine(day, datetime.time.fromisoformat(event[key]), ZONE) for key in ("from", "to"))
        # One that ends at an earlier hour than it begins ends on the next day.
        times.append((start, end if end > start else end + datetime.timedelta(days=1)))
    start, end = min(time[0] for time in times), max(time[1] for time in times)
    since = start.replace(hour=0 if own else 12, minute=0)
    if start.hour < 16:
        since = (start - datetime.timedelta(days=1)).replace(hour=20, minute=0)
    names = ", ".join(event["name"] for event in events)
    return Kept(since, end + datetime.timedelta(hours=1), f"{names}, {start:%d.%m. %H:%M} to {end:%H:%M}")


def kept(got: dict, venue: Venue) -> list[Kept]:
    """By an answer of dcontroller, for its yesterday, which can have ended after midnight, its today and its tomorrow."""
    plan = venue.weekly | {slot["slot"]: list(slot["events"]) for slot in got["plan"]}
    today = datetime.datetime.fromtimestamp(got["now"], ZONE).date()
    days = []
    for day in (today + datetime.timedelta(days=more) for more in (-1, 0, 1)):
        # What is planned for a date takes the place of its weekday, also when that is nothing.
        own = str(day) in plan
        if events := plan[str(day)] if own else plan.get(f"{day:%A}".lower()):
            days.append(of_day(day, events, own))
    return days


def planned(venue: Venue, now: datetime.datetime) -> list[Kept]:
    """Fails while an event runs, and when the plan cannot be read. There are services every week, so an empty one is broken."""
    try:
        done = subprocess.run(["curl", "--silent", "--show-error", "--fail", "--max-time", "10", *venue.to_plan, PLAN], check=True,
                              capture_output=True, text=True, timeout=15)
        got = json.loads(done.stdout)
        days, stops = kept(got, venue), got["stop"]
        if not got["plan"]:
            raise ValueError("nothing is in it")
        # Its days and its `stop` go by the clock there. A smaller fault changes nothing, because the days beside today count too.
        if abs(got["now"] - now.timestamp()) > 3600:
            raise ValueError("the clock there is wrong")
    except (OSError, subprocess.SubprocessError, ArithmeticError, ValueError, KeyError, TypeError, AttributeError) as error:
        raise NotToBeHad(f"the plan of the events was not read: {error!r}") from error
    if stops is not False:
        raise NotToBeHad("an event runs by the plan of dcontroller")
    return days


def quiet(venue: Venue, now: datetime.datetime) -> None:
    """Fails when an event comes before the lease would end, while one is live, and when that cannot be read."""
    days = planned(venue, now)
    for at in (now, now + datetime.timedelta(seconds=HOLD_S)):
        if why := service(at, days):
            raise NotToBeHad(why)
    try:
        live = answer(f"{os.environ.get('RIG_RESTREAMER_AT', venue.restreamer)}/api/status")[1].get("event_live")
    except (OSError, ValueError) as error:
        raise NotToBeHad(f"whether an event is live was not read: {error}") from error
    if live is not False:
        raise NotToBeHad("an event is live" if live else "restreamer does not say whether an event is live")


def now() -> datetime.datetime:
    return datetime.datetime.now(ZONE)


class Strih:
    """The box, through the gateway of the fleet, which refuses it while another project holds the lease."""

    def __init__(self, venue: Venue) -> None:
        self.venue, self.name = venue, f"linux-{venue.strih}"
        # Only a flag, because a signal sets it too, at any moment. What drives the strih looks at it; the way back does not.
        self.stopped = False

    def run(self, command: str, timeout: float = 100) -> int:
        try:
            # In a session of its own, a Ctrl-C does not reach it.
            done = subprocess.run([*CALL, str(int(timeout)), self.name, "Shell", command], check=False, text=True, errors="replace",
                                  stdout=subprocess.PIPE, stderr=subprocess.STDOUT, timeout=timeout + GRACE_S,
                                  start_new_session=True)
        except subprocess.TimeoutExpired:
            return 124
        except OSError as error:
            say(f"the gateway did not start: {error}")
            return 126
        if done.stdout:
            say(done.stdout.rstrip())
        return done.returncode

    def box(self, what: str, timeout: float = 100) -> int:
        """A step of rig_box.py."""
        return self.run(f"{self.venue.box}python3 -I {THERE}/rig_box.py {what}", timeout)

    def put(self, file: Path) -> None:
        try:
            subprocess.run([*CALL, "200", self.name, "put", str(file), f"{THERE}/{file.name}"], check=True,
                           stdout=subprocess.DEVNULL, timeout=200 + GRACE_S, start_new_session=True)
        except (OSError, subprocess.SubprocessError) as error:
            raise RuntimeError(f"{file.name} did not get to the strih: {error}") from error

    def ready(self) -> None:
        """Puts rig_box.py there."""
        if self.run(f"mkdir -p {THERE}", 30):
            raise RuntimeError("the gateway does not lead to the strih")
        self.put(Path(__file__).with_name("rig_box.py"))

    def test(self, command: str, timeout: float, before: str = "") -> int:
        """A program there that lasts, in a unit of its own: when nobody here waits for it any more it goes on, and rig_box.py
        ends it by that unit before it puts anything back. The gateway gives up a little before this does."""
        unit = (f"systemd-run --user --quiet --collect --wait --pipe --unit=vsw-rig-test --property=CPUAffinity={self.venue.cores} "
                f"--working-directory={THERE} {command}")
        return self.follow([*CALL, str(max(1, int(timeout - GRACE_S))), self.name, "Shell",
                            f"export XDG_RUNTIME_DIR=${{XDG_RUNTIME_DIR:-/run/user/$(id -u)}}; {before}{unit}"], timeout)

    def follow(self, program: list[str], timeout: float, **how) -> int:
        """A program here that drives the strih. It ends when `stopped` is set, and then none begins any more."""
        if self.stopped:
            return 125
        until = time.monotonic() + max(1, timeout)
        with subprocess.Popen(program, start_new_session=True, **how) as running:
            try:
                while running.poll() is None:
                    if self.stopped:
                        return 125
                    if time.monotonic() > until:
                        say("the tests took too long")
                        return 124
                    time.sleep(0.1)
                return running.returncode
            finally:
                if running.poll() is None:
                    # With everything that it has started: a browser would go on pressing.
                    os.killpg(running.pid, signal.SIGKILL)

    def rest(self, seconds: float) -> None:
        until = time.monotonic() + seconds
        while not self.stopped and time.monotonic() < until:
            time.sleep(0.1)


class Lease:
    def __init__(self, key: str, run_id: str, url: str, resources: str) -> None:
        self.key, self.id, self.lost = key, "", ""
        self.wish = {"repo": "zbynekdrlik/vswitcher", "run_id": run_id, "run_url": url, "job": "load test",
                     "max_hold_s": HOLD_S, "reason": "vswitcher tests on real hardware (vswitcher#39)",
                     "resources": resources}
        # When the last good heartbeat was asked for, and the last one with which the guard on the strih was wound up.
        self.good, self.wound = time.time(), 0.0
        self.over, self.guarded = threading.Event(), False

    def take(self, strih: Strih) -> None:
        """Asks again with the same run, which keeps its place in the line."""
        until, unheard = time.monotonic() + WAIT_S, 0.0
        while not strih.stopped or time.monotonic() < unheard:
            self.good = time.time()
            try:
                code, got = answer(f"{LEASE}/rig-lease/acquire", self.wish, self.key)
                unheard = 0.0
            except (OSError, ValueError) as error:
                # Its server may be starting again. It may also have given the lease, and says so when it is asked again:
                # nobody else would get the strih until that lease ends.
                code, got = 0, {"error": f"no answer: {error}"}
                unheard = unheard or time.monotonic() + GIVE_BACK_S
            if code == 200:
                self.id = got["lease_id"]
                return
            said = json.dumps(got)[:300]
            if code not in (0, 409) or time.monotonic() > max(until, unheard):
                raise NotToBeHad(f"the lease was refused ({code}): {said}")
            say(f"the strih is held: {said}")
            strih.rest(ASK_S)
            if strih.stopped:
                time.sleep(ASK_S / 30)
        raise NotToBeHad("it was ended while it waited for the lease")

    def keep(self, strih: Strih) -> None:
        """Each good heartbeat winds the guard up. One that says the lease is gone ends the test."""
        while not self.over.wait(BEAT_S):
            asked = time.time()
            try:
                code, got = answer(f"{LEASE}/rig-lease/heartbeat", {"lease_id": self.id}, self.key)
                if code == 200:
                    self.good = asked
                    if self.guarded and strih.box(f"wind {asked:.0f}", 20) == 0:
                        self.wound = asked
                    continue
            except (OSError, ValueError, subprocess.TimeoutExpired) as error:
                say(f"no heartbeat: {error}")
                continue
            say(f"heartbeat: {code} {json.dumps(got)[:300]}")
            if code in (404, 409):
                self.lost, strih.stopped = f"the lease is gone ({code})", True
                return

    def watch(self, strih: Strih) -> None:
        """Ends the test before the guard does. The lease is still ours, and is kept until what cut before cuts again."""
        while not self.over.wait(UNWOUND_S / 100):
            if time.time() - self.wound > UNWOUND_S:
                strih.stopped = True
                return say(f"the guard was not wound up for {UNWOUND_S} s, so the test ends")

    def give_back(self) -> None:
        """The tests are over, so nothing here changes how they ended."""
        self.over.set()
        until = time.monotonic() + GIVE_BACK_S
        while True:
            try:
                code, got = answer(f"{LEASE}/rig-lease/release", {"lease_id": self.id}, self.key)
            except (OSError, ValueError) as error:
                code, got = 0, {"error": f"no answer: {error}"}
            if code == 200:
                return say("the lease is given back")
            if code in (404, 409):
                return say(f"the lease was gone already ({code})")
            if time.monotonic() > until:
                return say(f"THE LEASE WAS NOT GIVEN BACK, it ends by itself ({code}): {json.dumps(got)[:300]}")
            time.sleep(ASK_S / 6)


def card(strih: Strih, archive: Path, left: float) -> int:
    """nextest wants a workspace there: its manifest, which may be empty, and the folders of the crates. The test of a
    screen wants Xvfb. Nothing is installed on the strih for tests (camera-box, #39), so its package is only unpacked."""
    crates = " ".join(f"ws/crates/{one.parent.name}" for one in sorted(CRATES.glob("*/Cargo.toml")))
    nextest = shutil.which("cargo-nextest")
    if not nextest:
        raise RuntimeError("cargo-nextest is not here")
    began = time.monotonic()
    for file in (archive, Path(nextest)):
        strih.put(file)
    return strih.test(
        f"-E PATH={THERE}/xvfb/usr/bin:/usr/bin:/bin -E DISPLAY=:0 -E TMPDIR={THERE}/tests ./cargo-nextest nextest run "
        f"--archive-file {archive.name} --extract-to {THERE}/tests --workspace-remap {THERE}/ws -j 1 --no-fail-fast "
        f"-E 'binary(card) or test(card::)'",
        left - (time.monotonic() - began), f"cd {THERE} && chmod +x cargo-nextest && mkdir -p tests {crates} && "
        "touch ws/Cargo.toml && apt-get download -qq xvfb && dpkg -x xvfb_*.deb xvfb && ")


def release(strih: Strih, archive: Path, left: float) -> int:
    """Whether an event is live is read again right before the switch, and rig_release.py does so with a recording."""
    began = time.monotonic()
    for file in (archive, Path(__file__).with_name("rig_release.py")):
        strih.put(file)
    if left - (time.monotonic() - began) < OVER_S + LOOK_S + PRESS_S:
        raise NotToBeHad("the way to the strih took so long that no time is left for the test")
    quiet(strih.venue, now())
    if strih.test(f"python3 -I {THERE}/rig_release.py over {THERE}/{archive.name}", OVER_S):
        say("the release did not begin to cut")
        return 1
    if looked := strih.test(LOOK, left - (time.monotonic() - began) - PRESS_S):
        # The look may go on there, or the guard may have put back what cuts for real. Nobody presses anything then.
        return looked
    # The browsers are here, as a phone is somewhere in the network of the strih.
    return strih.follow(["npx", "playwright", "test", "--config", "rig.config.ts"], left - (time.monotonic() - began), cwd=E2E,
                        env=os.environ | {"VSWITCHER_AT": strih.venue.page})


def back(lease: Lease, strih: Strih, until: float) -> int:
    """What cut before cuts again. As long as it does not, the lease is kept: nobody else is to find the strih like that."""
    while (ended := strih.box("end", END_S)) not in (0, BACK) and not lease.lost and time.monotonic() + ASK_S < until:
        say("What cut before is not put back yet.")
        time.sleep(ASK_S / 6)
        # When the strih started again, nothing is there any more but the note on its disk.
        with contextlib.suppress(RuntimeError):
            strih.ready()
    if ended not in (0, BACK):
        say("What cut before was not put back. The guard on the strih goes on trying as long as the strih is ours.")
    return ended


def hold(lease: Lease, strih: Strih, test) -> int:
    """Everything between taking the lease and giving it back. The lease goes last."""
    lease.take(strih)
    began, ended = time.monotonic(), 0
    try:
        threading.Thread(target=lease.keep, args=(strih,), daemon=True).start()
        quiet(strih.venue, now())
        strih.ready()
        # From here on the strih is not as it was until `back` or the strih itself says so.
        lease.wound, begun, ended = lease.good, None, 1
        try:
            begun = strih.box(f"begin {lease.wound:.0f}")
            if begun == IN_USE:
                raise NotToBeHad("the strih is in use")
            lease.guarded = True
            threading.Thread(target=lease.watch, args=(strih,), daemon=True).start()
            if begun:
                raise NotToBeHad(f"the strih did not say whether it is free ({begun})")
            result = test(TEST_S - (time.monotonic() - began))
        finally:
            # A strih in use was left alone. Else the guard may be there also when nobody heard that, and `end` ends it.
            ended = 0 if begun == IN_USE else back(lease, strih, began + HOLD_S)
        if lease.lost:
            say(lease.lost)
        return 1 if result or ended or lease.lost else 0
    finally:
        if ended in (0, BACK):
            lease.give_back()
        else:
            # Nobody else is to have the strih while its guard may switch it.
            lease.over.set()
            say("The lease is not given back. It ends by itself 180 s after its last heartbeat.")


def main() -> int:
    ask = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ask.add_argument("what", choices=["card", "release"])
    ask.add_argument("archive", type=Path)
    ask.add_argument("--run", default=f"vswitcher-{os.getpid()}-{int(time.time())}", help="the name of this run")
    ask.add_argument("--url", default="https://github.com/zbynekdrlik/vswitcher/issues/39", help="where it is read about")
    ask.add_argument("--at", choices=VENUES, default="snv", help="the house")
    given = ask.parse_args()
    venue = VENUES[given.at]
    # Without OBS the program of the stream computer stops and changes, so its holder has to know.
    test, needs = {"card": (card, venue.strih), "release": (release, f"{venue.strih},{venue.stream}")}[given.what]
    lease = Lease(os.environ.pop("RIG_LEASE_TOKEN").strip(), given.run, given.url, needs)
    strih = Strih(venue)

    def ended(number: int, _frame) -> None:
        """Somebody ends this run, or closes its terminal. The test ends, and everything after it goes its way."""
        strih.stopped = True
        with contextlib.suppress(OSError):
            # Not `say`, which may be just what this came into.
            os.write(1, f"Ended by hand ({signal.Signals(number).name}): what cut before is put back first.\n".encode())

    for one in ENDS:
        signal.signal(one, ended)
    try:
        quiet(venue, now())
        return hold(lease, strih, lambda left: test(strih, given.archive, left))
    except NotToBeHad as why:
        say(f"Not run: {why}")
        return 3
    except RuntimeError as why:
        say(str(why))
        return 1
    finally:
        # All of it is done, and a late signal would only change how this run ended.
        for one in ENDS:
            signal.signal(one, signal.SIG_IGN)


if __name__ == "__main__":
    sys.exit(main())
