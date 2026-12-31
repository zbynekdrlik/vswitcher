"""The way to the strih and back, on a rig of its own: a lease server, a gateway that runs everything here, and small
programs in the place of systemd and of the switch of the strih."""

import datetime
import http.server
import json
import os
import shutil
import signal
import socket
import socketserver
import subprocess
import sys
import tempfile
import threading
import time
import unittest
from pathlib import Path
from unittest import mock

import rig_box
import rig_release
import rig_test

HERE = Path(__file__).parent

GATEWAY = """#!/usr/bin/env python3
import os, pathlib, shutil, subprocess, sys, time
args = sys.argv[sys.argv.index(f"linux-strih-{os.environ['VENUE']}") + 1:]
here = lambda text: text.replace("/dev/shm/vsw-rig", os.environ["RIG"] + "/shm")
if args[0] == "put":
    time.sleep(float(os.environ.get("SLOW", "0")))
    shutil.copy(args[1], here(args[2]))
    sys.exit()
refused = pathlib.Path(os.environ["RIG"], "refused")
if refused.exists() and refused.read_text() in args[1]:
    sys.exit(1)
# What was begun there goes on when nobody waits for it here any more.
code = subprocess.run(["bash", "-c", here(args[1])], start_new_session=True).returncode
unheard = pathlib.Path(os.environ["RIG"], "unheard")
if unheard.exists() and unheard.read_text() in args[1]:
    unheard.unlink()
    code = 126
sys.exit(code)
"""
# A unit is a file with the number of its program, and an empty file when it does not run.
SYSTEMD_RUN = """#!/usr/bin/env bash
unit=; wait=; tied=
while [[ $1 == -* ]]; do case $1 in --unit=*) unit=${1#--unit=};; --wait) wait=1;; --property=CPUAffinity="$CORES") tied=1;; -E) shift;; esac; shift; done
# The intercom of the strih has cores of its own.
[ -n "$tied" ] || { echo "$unit may run on every core"; exit 98; }
unit=$RIG/${unit%.service}.service
if [ -n "$wait" ]; then "$@" & echo $! > "$unit"; wait $!; code=$?; : > "$unit"; exit $code; fi
setsid "$@" > "$unit.log" 2>&1 & echo $! > "$unit"
"""
SYSTEMCTL = """#!/usr/bin/env bash
echo "$*" >> "$RIG/asked"
case $2 in list-unit-files) cat "$RIG/disabled" 2> /dev/null; exit;; daemon-reload) [ ! -e "$RIG/no-reload" ]; exit;; disable) [ ! -e "$RIG/no-disable" ]; exit;; start)
    [ "$3" = vswitcher-tray.service ] && [ -e "$RIG/no-tray" ] && exit 1
    # The installed one, when that of a release is gone.
    [ "$3" = vswitcher-server.service ] && [ -e "$RIG/never-a-server" ] && [ ! -e "$RIG/run/systemd/user.control/$3" ] && exit 1
    [ "$3" = vswitcher-server.service ] && [ -e "$RIG/no-server" ] && mv "$RIG/no-server" "$RIG/no-server-once" && exit 1
    exit 0;; esac
unit=$RIG/${!#}; pid=$(cat "$unit" 2>/dev/null); 
[ -n "$pid" ] || { [ "$2" = stop ]; exit; }
case $2 in stop) : > "$unit"; kill "$pid" 2>/dev/null;; is-active) kill -0 "$pid" 2>/dev/null;; esac
"""
CUTTER = """#!/usr/bin/env bash
echo "strih-cutter $1" >> "$RIG/asked"
[ -e "$RIG/stuck" ] && exit 1
# For a moment both say that they are on.
[ -e "$RIG/slow" ] && { echo both > "$RIG/cuts"; (sleep 1; echo "$1" > "$RIG/cuts") & exit; }
echo "$1" > "$RIG/cuts"
"""
# In the place of the tests: they let vswitcher cut, as a release under test does. Without LEAVES they switch nothing, as
# those of the card, and what the operator does meanwhile is OPERATOR. It wants the same folders as the real one.
NEXTEST = """#!/usr/bin/env python3
import os, pathlib, sys, time
shm, args = pathlib.Path(os.environ["RIG"], "shm"), sys.argv
ws = pathlib.Path(args[args.index("--workspace-remap") + 1])
if not (ws / "Cargo.toml").exists() or not all((ws / "crates" / one).is_dir() for one in ("vs-view", "vs-engine", "vs-out")):
    sys.exit(96)
if not (shm / "xvfb/usr/bin/Xvfb").exists():
    sys.exit(97)
leaves = os.environ.get("LEAVES", "vswitcher")
if leaves:
    note = pathlib.Path.home() / ".local/state/vswitcher-rig-before"
    note.parent.mkdir(parents=True, exist_ok=True)
    note.write_text((shm / "before").read_text())
if cuts := leaves or os.environ.get("OPERATOR"):
    (shm.parent / "cuts").write_text(cuts)
if os.environ.get("MUTE"):
    (shm.parent / "mute").touch()
time.sleep(float(os.environ.get("LASTS", "0")))
sys.exit(int(os.environ.get("RESULT", "0")))
"""
# The strih has no Xvfb of its own. Its package is unpacked in the folder of the tests.
APT_GET = """#!/usr/bin/env bash
[ "$*" = "download -qq xvfb" ] && [ ! -e "$RIG/no-package" ] && touch xvfb_1_amd64.deb
"""
DPKG = """#!/usr/bin/env bash
[ "$1 $2 $3" = "-x xvfb_1_amd64.deb xvfb" ] && mkdir -p xvfb/usr/bin && touch xvfb/usr/bin/Xvfb
"""
# Who takes the program of the strih over NDI.
SS = """#!/usr/bin/env bash
peer=${SPARE_PEER:-127.0.0.1}
# The first one who asks is `begin`.
[ -e "$RIG/spare-asked" ] || { touch "$RIG/spare-asked"; peer=${SPARE_BEFORE:-127.0.0.1}; }
echo "0 0 10.0.0.1:5961 $peer:50000"
"""
NPX = """#!/usr/bin/env bash
echo "the page at $VSWITCHER_AT: $*"; echo $$ > "$RIG/browser"; [ -z "$PRESSES" ] || exec sleep "$PRESSES"; exit "${PAGE:-0}"
"""
# The strih starts again while a release cuts: only its disk is as it was, and the installed vswitcher comes up.
RESTART = """#!/usr/bin/env python3
import os, pathlib, shutil, signal
rig = pathlib.Path(os.environ["RIG"])
os.kill(int((rig / "vsw-rig-guard.service").read_text()), signal.SIGKILL)
(rig / "vsw-rig-guard.service").write_text("")
for memory in ("shm", "run/systemd"):
    shutil.rmtree(rig / memory)
raise SystemExit(1)
"""
PROGRAMS = {"restart": RESTART, "remoteos-call": GATEWAY, "npx": NPX, "systemd-run": SYSTEMD_RUN, "systemctl": SYSTEMCTL,
            "strih-cutter": CUTTER, "ss": SS, "cargo-nextest": NEXTEST, "apt-get": APT_GET, "dpkg": DPKG}


# In the place of the program that alone may read the key. As that one, it kills what it runs right after a signal, and
# hands on what was said only when it is over.
AIRULESET = """#!/usr/bin/env python3
import os, subprocess, sys
command = sys.argv[sys.argv.index("--") + 1:]
assert command[1].endswith("rig_test.py"), command
said = subprocess.run([sys.executable, "-c", os.environ["RIG_RUN"], *command[2:]], env=os.environ | {"RIG_LEASE_TOKEN": "secret"},
                      stdout=subprocess.PIPE, stderr=subprocess.STDOUT, text=True)
print(said.stdout)
sys.exit(said.returncode)
"""


class Rig(unittest.TestCase):
    def setUp(self):
        folder = tempfile.TemporaryDirectory()
        self.addCleanup(folder.cleanup)
        self.rig = Path(folder.name)
        # A guard that sleeps while its folder goes would look for it for ever.
        self.addCleanup(subprocess.run, ["pkill", "-KILL", "-f", f"{self.rig}/shm/rig_box.py guard"], check=False)
        (self.rig / "bin").mkdir()
        for name, text in PROGRAMS.items():
            (self.rig / "bin" / name).write_text(text)
            (self.rig / "bin" / name).chmod(0o755)
        (self.rig / "cuts").write_text("obs")
        (self.rig / "archive.tar.zst").write_text("tests")
        self.note = self.rig / "home/.local/state/vswitcher-rig-before"
        self.log = self.rig / "obs-studio/logs/today.txt"
        self.log.parent.mkdir(parents=True)
        self.log.write_text("10:00:00.000: OBS 32.0.0\n")
        self.program(42, "obs", "/srv/other", self.log)
        self.live, self.camera, self.beat, self.calls = False, False, 200, []
        # No event on the days that have one every week, so that the tests run on them too.
        self.plan = {"now": time.time(), "stop": False, "plan": [slot(day) for day in ("wednesday", "thursday", "sunday")]}
        self.acquire, self.gives_back, self.thinks_s = [200], [200], 0
        rig = self

        class Server(http.server.BaseHTTPRequestHandler):
            def do_GET(self):
                name = self.path.split("/")[1]
                if self.path.endswith("/v1/state"):
                    self.say(200, {"recording": {"active": False}, "cameraRecordings": {"cam2": {"active": rig.camera}}})
                elif name == "obs" and (rig.rig / "mute").exists():
                    (rig.rig / "mute").unlink()
                    self.wfile.write(b"HTTP/1.0 200 OK\r\nContent-Length: 99\r\n\r\n{")
                else:
                    self.say(200, {"event_live": rig.live} if name == "restreamer" else rig.plan if name == "plan" else
                             {"state": "on" if rig.cuts() in (name, "both") else "off"})

            def do_PUT(self):
                body = json.loads(self.rfile.read(int(self.headers["Content-Length"])))
                if rig.cuts() == self.path.split("/")[1] and body == {"state": "off"}:
                    (rig.rig / "cuts").write_text("nothing")
                self.say(200, {})

            def do_POST(self):
                body = json.loads(self.rfile.read(int(self.headers["Content-Length"])))
                what = self.path.split("/")[-1]
                rig.calls.append((what, body, self.headers["Authorization"], rig.cuts()))
                code = 200
                if what == "acquire":
                    time.sleep(rig.thinks_s)
                if what in ("acquire", "release"):
                    codes = rig.acquire if what == "acquire" else rig.gives_back
                    code = codes.pop(0) if len(codes) > 1 else codes[0]
                elif what == "heartbeat":
                    code = rig.beat
                if code == "breaks off":
                    self.wfile.write(b"HTTP/1.0 502 Bad Gateway\r\nContent-Length: 99\r\n\r\n{")
                    return
                if not code:
                    return
                self.say(code, {"lease_id": "7"} if code == 200 else {"holder": "camera-box"})

            def say(self, code, body):
                self.send_response(code)
                self.end_headers()
                self.wfile.write(json.dumps(body).encode())

            def log_message(self, *_):
                pass

        server = http.server.ThreadingHTTPServer(("127.0.0.1", 0), Server)
        threading.Thread(target=server.serve_forever, daemon=True).start()
        self.addCleanup(server.server_close)
        self.addCleanup(server.shutdown)
        self.at = f"http://127.0.0.1:{server.server_port}"

    def program(self, number, name, *files):
        """A program with open files, as /proc shows it."""
        folder = self.rig / f"proc/{number}"
        (folder / "fd").mkdir(parents=True)
        (folder / "comm").write_text(name + "\n")
        for handle, file in enumerate(files):
            (folder / f"fd/{handle}").symlink_to(file)

    def run_it(self, change="", what="card", archive="archive.tar.zst", interrupt=None, by_hand=False, at="snv", **env):
        env = os.environ | {
            "VENUE": at, "CORES": "4-15", "RIG_PLAN_AT": f"{self.at}/plan",
            "RIG": str(self.rig), "PATH": f"{self.rig}/bin:{os.environ['PATH']}", "RIG_LEASE_TOKEN": "secret\n",
            "RIG_LEASE_AT": self.at, "RIG_RESTREAMER_AT": f"{self.at}/restreamer", "VSW_RIG": f"{self.rig}/shm",
            "VSW_RIG_PROC": f"{self.rig}/proc", "VSW_RIG_VSWITCHER": f"{self.at}/vswitcher",
            "VSW_RIG_OBS": f"{self.at}/obs", "VSW_RIG_UNWOUND_S": "4", "VSW_RIG_STREAM": "127.0.0.1", "VSW_RIG_SPARE_S": "3",
            "VSW_RIG_OURS_S": "60",
            "HOME": f"{self.rig}/home", "XDG_RUNTIME_DIR": f"{self.rig}/run"} | env
        begin = (f"import os, pathlib, sys; sys.path.insert(0, {str(HERE)!r}); import rig_test as r\n"
                 "r.ASK_S = 0.1; r.BEAT_S = 0.3; r.GRACE_S = 1; r.GIVE_BACK_S = 1\n")
        run = f"{begin}{change}\nsys.exit(r.main())"
        program = [str(HERE / "rig.sh")] if by_hand else [sys.executable, "-c", run]
        with subprocess.Popen([*program, what, str(self.rig / archive), "--run", "run-1", *(["--at", at] if at != "snv" else [])], start_new_session=True,
                              env=env | {"RIG_RUN": run}, stdout=subprocess.PIPE, stderr=subprocess.STDOUT, text=True) as ran:
            if interrupt:
                interrupt(ran)
            said = ran.communicate(timeout=60)[0]
        return ran.returncode, said

    def cuts(self):
        return (self.rig / "cuts").read_text().strip()

    def names(self):
        return [call[0] for call in self.calls]

    def left_there(self):
        return sorted(one.name for one in (self.rig / "shm").iterdir())

    def later(self, seconds, file):
        """What stands in the way goes after a while."""
        (self.rig / file).touch()
        timer = threading.Timer(seconds, (self.rig / file).unlink)
        timer.start()
        self.addCleanup(timer.join)

    def obs_comes_back(self):
        until = time.monotonic() + 25
        while self.cuts() != "obs" and time.monotonic() < until:
            time.sleep(0.1)
        self.assertEqual(self.cuts(), "obs")

    def test_the_strih_is_as_it_was_before_the_lease_is_given_back(self):
        code, said = self.run_it()
        self.assertEqual(code, 0, said)
        what, wish, key, _ = self.calls[0]
        self.assertEqual((what, wish["resources"], wish["max_hold_s"], key), ("acquire", "strih-snv", 900, "Bearer secret"))
        self.assertEqual((self.calls[-1][0], self.calls[-1][3]), ("release", "obs"))
        self.assertEqual(self.left_there(), ["ended", "rig_box.py"])
        self.assertEqual((self.rig / "vsw-rig-guard.service").read_text(), "")

    def test_tests_that_fail_leave_the_strih_as_it_was(self):
        code, said = self.run_it(RESULT="100")
        self.assertEqual(code, 1, said)
        self.assertEqual((self.cuts(), self.names()[-1]), ("obs", "release"))

    def test_it_waits_in_the_line_with_one_name(self):
        self.acquire = [409, 409, 200]
        code, said = self.run_it()
        self.assertEqual(code, 0, said)
        self.assertEqual([call[1]["run_id"] for call in self.calls if call[0] == "acquire"], ["run-1"] * 3)

    def test_a_strih_that_does_not_come_free_is_not_a_pass(self):
        self.acquire = [409]
        code, said = self.run_it("r.WAIT_S = 0.5")
        self.assertEqual(code, 3, said)
        self.assertIn("camera-box", said)
        self.assertEqual(set(self.names()), {"acquire"})

    def test_a_lease_that_is_gone_ends_the_tests_at_once(self):
        self.beat = 409
        code, said = self.run_it(LASTS="50")
        self.assertEqual(code, 1, said)
        self.assertIn("the lease is gone", said)
        self.assertEqual(self.cuts(), "obs")

    def test_tests_that_take_too_long_are_ended(self):
        code, said = self.run_it("r.TEST_S = 3", LASTS="50")
        self.assertEqual(code, 1, said)
        self.assertIn("took too long", said)
        self.assertEqual(self.cuts(), "obs")

    def test_a_guard_that_is_wound_up_leaves_long_tests_alone(self):
        code, said = self.run_it(LASTS="8")
        self.assertEqual(code, 0, said)
        self.assertEqual((self.rig / "vsw-rig-guard.service.log").read_text(), "")

    def test_tests_that_switch_nothing_leave_the_switch_to_the_operator(self):
        code, said = self.run_it(LEAVES="", OPERATOR="vswitcher")
        self.assertEqual((code, self.cuts()), (1, "vswitcher"), said)
        self.assertIn("somebody else has changed that", said)

    def test_an_answer_that_does_not_come_once_switches_nothing(self):
        code, said = self.run_it(LEAVES="", MUTE="1")
        self.assertEqual((code, self.cuts(), (self.rig / "mute").exists()), (0, "obs", False), said)
        self.assertNotIn("strih-cutter", (self.rig / "asked").read_text())

    def test_the_guard_goes_on_after_an_answer_that_broke_off(self):
        (self.rig / "stuck").touch()
        code, said = self.run_it("r.HOLD_S = 5")
        self.assertEqual(code, 1, said)
        (self.rig / "mute").touch()
        time.sleep(3)
        (self.rig / "stuck").unlink()
        self.obs_comes_back()

    def test_nothing_drives_the_strih_any_more_when_the_guard_comes(self):
        """Neither when the server of the lease has a fault, nor when the gateway does not lead to the strih."""
        for self.beat, refused in ((500, "nothing"), (0, "nothing"), (200, "rig_box.py wind")):
            (self.rig / "refused").write_text(refused)
            code, said = self.run_it("r.UNWOUND_S = 1.5", LASTS="50")
            self.assertEqual((code, self.cuts()), (1, "obs"), said)
            self.assertIn("was not wound up", said)
            self.assertEqual((self.rig / "vsw-rig-guard.service.log").read_text(), "")
            self.calls.clear()

    def test_when_the_job_dies_the_strih_goes_back_by_itself(self):
        code, said = self.run_it("def dies(*_):\n"
                                 "    rig = pathlib.Path(os.environ['RIG'])\n"
                                 "    (rig / 'home/.local/state').mkdir(parents=True)\n"
                                 "    (rig / 'home/.local/state/vswitcher-rig-before').write_text('obs')\n"
                                 "    (rig / 'cuts').write_text('vswitcher'); os._exit(9)\n"
                                 "r.card = dies")
        self.assertEqual((code, self.cuts()), (9, "vswitcher"), said)
        self.obs_comes_back()
        until = time.monotonic() + 10
        while len(self.left_there()) > 1 and time.monotonic() < until:
            time.sleep(0.1)
        self.assertEqual(self.left_there(), ["rig_box.py"])

    def test_what_another_run_has_left_does_not_get_into_this_one(self):
        (self.rig / "shm/tests").mkdir(parents=True)
        self.note.parent.mkdir(parents=True)
        self.note.write_text("obs")
        code, said = self.run_it(LEAVES="")
        self.assertEqual(code, 0, said)
        self.assertNotIn("strih-cutter", (self.rig / "asked").read_text())
        self.assertEqual((self.note.exists(), self.left_there()), (False, ["ended", "rig_box.py"]))

    def test_what_another_run_has_not_put_back_is_said(self):
        self.note.parent.mkdir(parents=True)
        self.note.write_text("obs")
        (self.rig / "cuts").write_text("vswitcher")
        code, said = self.run_it()
        self.assertEqual((code, self.cuts(), self.note.read_text(), self.names()[-1]), (3, "vswitcher", "obs", "release"), said)
        self.assertIn("another run has not put back what cut before: obs. Now: vswitcher", said)

    def test_the_lease_is_kept_until_the_strih_is_back(self):
        self.later(9, "stuck")
        code, said = self.run_it()
        self.assertEqual(code, 0, said)
        self.assertIn("not put back yet", said)
        self.assertEqual((self.calls[-1][0], self.calls[-1][3]), ("release", "obs"))

    def test_what_is_not_put_back_is_said_and_the_guard_goes_on(self):
        (self.rig / "stuck").touch()
        code, said = self.run_it("r.HOLD_S = 5")
        self.assertEqual(code, 1, said)
        self.assertIn("What cut before was not put back", said)
        # While the guard may switch, nobody else is to have the strih.
        self.assertNotIn("release", self.names())
        (self.rig / "stuck").unlink()
        self.obs_comes_back()

    def test_a_gateway_that_does_not_start_any_more_does_not_give_the_strih_away(self):
        # Not by taking it out of PATH: a real one may follow there.
        gone = ("real = r.card\ndef card(*what):\n    code = real(*what)\n"
                "    r.CALL = ('/no/such/gateway',)\n    return code\nr.card = card; r.HOLD_S = 5")
        code, said = self.run_it(gone)
        self.assertEqual(code, 1, said)
        self.assertIn("What cut before was not put back", said)
        self.assertNotIn("release", self.names())
        self.obs_comes_back()

    def test_the_guard_does_not_touch_a_strih_that_may_be_somebody_elses(self):
        name = self.release()
        look = f"r.HOLD_S = 5; r.LOOK = 'touch {self.rig}/stuck {self.rig}/no-disable'"
        code, said = self.run_it(look, "release", name, VSW_RIG_OURS_S="6")
        self.assertEqual(code, 1, said)
        log, until = self.rig / "vsw-rig-guard.service.log", time.monotonic() + 20
        while "not put back, and" not in log.read_text() and time.monotonic() < until:
            time.sleep(0.1)
        for one in ("stuck", "no-disable"):
            (self.rig / one).unlink()
        time.sleep(2)
        self.assertEqual((self.cuts(), self.note.read_text()), ("vswitcher", "obs"), said)
        # What cuts needs the files of the release, until somebody has put OBS back.
        units = self.rig / "run/systemd/user.control"
        self.assertTrue((self.rig / "shm/release").exists() and list(units.iterdir()))
        self.assertEqual(self.run_it(LEAVES="")[0], 3)
        self.assertTrue((self.rig / "shm/release").exists() and list(units.iterdir()))
        (self.rig / "cuts").write_text("obs")
        code, said = self.run_it(LEAVES="")
        self.assertEqual((code, self.cuts(), self.note.exists(), list(units.iterdir())), (0, "obs", False, []), said)

    def test_the_lease_is_kept_from_the_beginning(self):
        code, said = self.run_it(SLOW="1.5")
        self.assertEqual(code, 0, said)
        self.assertEqual(self.names()[:3], ["acquire", "heartbeat", "heartbeat"])
        self.assertEqual(self.calls[1][3], "obs")

    def test_without_a_screen_for_the_tests_nothing_is_tested(self):
        (self.rig / "no-package").touch()
        code, said = self.run_it()
        self.assertEqual((code, self.cuts(), self.names()[-1]), (1, "obs", "release"), said)

    def test_a_full_disk_leaves_no_half_note(self):
        home, note = self.rig / "shm", self.rig / "state/note"
        home.mkdir()
        (home / "before").write_text("obs")
        with mock.patch.object(rig_box, "HOME", home), mock.patch.object(rig_box, "NOTE", note):
            with mock.patch.object(rig_box.os, "fsync", side_effect=OSError(28, "No space left on device")):
                self.assertRaises(OSError, rig_box.takes_over)
            self.assertFalse(note.exists())
            rig_box.takes_over()
            self.assertEqual((note.read_text(), [one.name for one in note.parent.iterdir()]), ("obs", ["note"]))

    def test_everything_counts_from_the_heartbeat(self):
        home = self.rig / "shm"
        home.mkdir()
        with mock.patch.object(rig_box, "HOME", home):
            # The strih has just started, and whoever comes has the lease.
            rig_box.ours()
            self.assertEqual(rig_box.wind(time.time()), 1)
            (home / "before").write_text("obs")
            self.assertEqual(rig_box.wind(time.time() + 1000), 0)
            self.assertAlmostEqual(rig_box.unwound(), 0, delta=1)
            rig_box.wind(time.time() - 139)
            rig_box.ours()
            rig_box.wind(time.time() - 141)
            with mock.patch.object(rig_box.subprocess, "run") as ran:
                for step in (lambda: rig_box.systemctl("stop", "a"), lambda: rig_box.switch("obs")):
                    self.assertRaisesRegex(RuntimeError, "somebody else's", step)
            ran.assert_not_called()

    def release(self):
        """An archive as pack.sh makes it, with nothing but the units in it, and a box with settings."""
        inside = self.rig / "vswitcher-v9.9.9"
        shutil.copytree(HERE.parent / "systemd", inside / "systemd")
        subprocess.run("sha256sum systemd/* > SHA256SUMS", shell=True, check=True, cwd=inside)
        name = "vswitcher-v9.9.9-linux-amd64.tar.zst"
        subprocess.run(["tar", "--create", "--zstd", "--file", name, inside.name], check=True, cwd=self.rig)
        (self.rig / "home/.local/state/vswitcher").mkdir(parents=True)
        stored = {"settings": {"fadeMs": 500, "buttons": ["cam2"]}, "views": {}}
        (self.rig / "home/.local/state/vswitcher/vswitcher.json").write_text(json.dumps(stored))
        return name

    def test_a_release_cuts_only_while_it_is_looked_at(self):
        look = (f"r.LOOK = 'cat {self.rig}/cuts {self.rig}/run/systemd/user.control/vswitcher-engine.service "
                f"{self.rig}/shm/state/vswitcher.json'")
        code, said = self.run_it(look, "release", self.release())
        self.assertEqual(code, 0, said)
        self.assertEqual(self.calls[0][1]["resources"], "strih-snv,stream-snv")
        self.assertIn("vswitcher", said)
        self.assertRegex(said, r"ExecStart=\S+/shm/release/bin/vswitcher-engine .*/shm/state/vswitcher.json")
        self.assertIn('{"settings": {"fadeMs": 500, "buttons": []}, "views": {}}', said)
        self.assertEqual((self.cuts(), list((self.rig / "run/systemd/user.control").iterdir())), ("obs", []))
        self.assertFalse(self.note.exists())
        asked = (self.rig / "asked").read_text()
        # An installed vswitcher that cuts would go on under the new units.
        self.assertRegex(asked, r"(?s)daemon-reload.*stop vswitcher.target \S.* vswitcher-engine.service.*start vswitcher-server")

    def test_a_release_is_looked_at_with_the_own_luts_of_the_box(self):
        archive = self.release()
        luts = self.rig / "home/.local/state/vswitcher/vswitcher.luts"
        luts.mkdir()
        (luts / "warm.json").write_text("the colours of warm")
        code, said = self.run_it(f"r.LOOK = 'cat {self.rig}/shm/state/vswitcher.luts/warm.json'", "release", archive)
        self.assertEqual(code, 0, said)
        self.assertIn("the colours of warm", said)

    def test_a_release_whose_lease_is_gone_does_nothing_there_any_more(self):
        self.beat = 409
        look = f"r.LOOK = \"bash -c 'sleep 6; echo vswitcher > {self.rig}/cuts'\""
        code, said = self.run_it(look, "release", self.release())
        self.assertEqual((code, self.cuts()), (1, "obs"), said)
        time.sleep(7)
        self.assertEqual(self.cuts(), "obs")

    def ends(self, when, number=signal.SIGINT):
        """Somebody ends the run as soon as `when` says so."""
        def interrupt(ran):
            until = time.monotonic() + 30
            while not when() and time.monotonic() < until:
                time.sleep(0.05)
            # As a terminal does, to everything that runs in it, and somebody who waits asks once more.
            for _ in range(2):
                os.killpg(ran.pid, number)
                time.sleep(0.5)
        return interrupt

    def test_a_run_that_is_ended_on_the_way_back_goes_all_of_it(self):
        self.later(4, "stuck")
        asked = self.rig / "asked"
        code, said = self.run_it(interrupt=self.ends(lambda: asked.exists() and "strih-cutter obs" in asked.read_text()))
        self.assertIn("Ended by hand", said)
        self.assertIn("not put back yet", said)
        self.assertEqual((code, self.calls[-1][0], self.calls[-1][3]), (0, "release", "obs"), said)

    def test_a_run_that_is_ended_while_it_gets_the_lease_gives_it_back(self):
        self.thinks_s = 1
        code, said = self.run_it(interrupt=self.ends(lambda: self.calls))
        self.assertEqual((code, self.names()[-1], self.cuts()), (1, "release", "obs"), said)

    def test_a_run_that_is_ended_before_it_heard_of_its_lease_gives_it_back(self):
        # Two answers get lost, and the lease may have been in any of them.
        self.acquire, self.thinks_s = [0, 0, 200], 1
        code, said = self.run_it("r.GIVE_BACK_S = 5", interrupt=self.ends(lambda: self.calls))
        self.assertEqual((code, self.names()[:3], self.names()[-1]), (1, ["acquire"] * 3, "release"), said)

    def test_a_run_that_is_ended_in_the_line_does_not_go_on_waiting(self):
        self.acquire = [409]
        code, said = self.run_it("r.ASK_S = 40", interrupt=self.ends(lambda: self.calls))
        self.assertEqual((code, self.names()), (3, ["acquire"]), said)

    def test_a_browser_does_not_outlive_a_run_that_was_stopped_by_hand(self):
        browser = self.rig / "browser"

        name, tool = self.release(), self.rig / "home/devel/airuleset/airuleset.py"
        tool.parent.mkdir(parents=True)
        tool.write_text(AIRULESET)
        for number, by_hand in ((signal.SIGTERM, False), (signal.SIGHUP, False), (signal.SIGINT, True)):
            browser.write_text("")

            code, said = self.run_it("r.LOOK = 'true'", "release", name, self.ends(browser.read_text, number), by_hand,
                                     PRESSES="50")
            self.assertEqual(code, 1, said)
            self.assertIn("Ended by hand", said)
            self.assertIn("the lease is given back", said)
            self.assertFalse(Path("/proc", browser.read_text().strip()).exists())
            self.assertEqual((self.cuts(), self.names()[-1]), ("obs", "release"), said)
            self.assertEqual((self.rig / "vsw-rig-guard.service").read_text(), "")

    def test_nobody_who_listens_is_needed_for_the_way_back(self):
        def interrupt(ran):
            ran.stdout.readline()
            ran.stdout.close()

        self.beat = 500
        self.run_it("r.UNWOUND_S = 1.5", interrupt=interrupt, LASTS="50")
        self.assertEqual((self.cuts(), self.names()[-1]), ("obs", "release"))
        # It was ended from here, and not by the guard.
        self.assertEqual((self.rig / "vsw-rig-guard.service.log").read_text(), "")

    def test_both_on_at_once_does_not_keep_the_strih(self):
        code, said = self.run_it(LEAVES="both")
        self.assertEqual((code, self.cuts()), (0, "obs"), said)
        self.assertNotIn("not put back yet", said)

    def test_a_switch_may_take_a_moment(self):
        (self.rig / "slow").touch()
        code, said = self.run_it()
        self.assertEqual((code, self.cuts()), (0, "obs"), said)
        self.assertNotIn("not put back yet", said)

    def test_an_answer_that_nobody_heard_is_asked_for_again(self):
        (self.rig / "unheard").write_text("rig_box.py end")
        code, said = self.run_it()
        self.assertEqual((code, self.cuts()), (0, "obs"), said)

    def test_no_guard_stays_when_nobody_heard_that_it_began(self):
        (self.rig / "unheard").write_text("rig_box.py begin")
        code, said = self.run_it()
        self.assertEqual((code, self.names()[-1]), (3, "release"), said)
        self.assertEqual((self.rig / "vsw-rig-guard.service").read_text(), "")

    def test_a_lease_server_that_starts_again_is_waited_for(self):
        self.acquire = [0, 409, 200]
        code, said = self.run_it()
        self.assertEqual(code, 0, said)
        self.assertIn("no answer", said)

    def test_nothing_drives_the_strih_after_the_lease_is_gone(self):
        self.beat = 409
        code, said = self.run_it("r.LOOK = 'sleep 50'", "release", self.release())
        self.assertEqual(code, 1, said)
        self.assertNotIn("the page at", said)
        self.obs_comes_back()

    def test_a_strih_on_which_nothing_cut_is_left_so(self):
        (self.rig / "cuts").write_text("nothing")
        code, said = self.run_it("r.LOOK = 'true'", "release", self.release(), SPARE_PEER="10.0.0.9")
        self.assertEqual((code, self.cuts()), (0, "nothing"), said)
        # Else it would start with the box.
        self.assertIn("disable --now vswitcher.target", (self.rig / "asked").read_text())

    def test_a_strih_that_starts_again_meanwhile_goes_back_too(self):
        code, said = self.run_it("r.LOOK = 'restart'", "release", self.release())
        self.assertEqual((code, self.calls[-1][0], self.calls[-1][3]), (1, "release", "obs"), said)
        self.assertEqual((self.note.exists(), self.left_there()), (False, ["ended", "rig_box.py"]))

    def test_a_vswitcher_that_cuts_again_is_not_stopped_again(self):
        (self.rig / "cuts").write_text("vswitcher")
        name = self.release()
        (self.rig / "no-tray").touch()
        code, said = self.run_it(f"r.LOOK = 'touch {self.rig}/no-server'", "release", name)
        self.assertEqual((code, self.cuts()), (0, "vswitcher"), said)
        self.assertIn("not put back yet", said)
        self.assertIn("its icon in the bar did not start", said)
        self.assertEqual((self.rig / "asked").read_text().count("disable --now vswitcher.target"), 1)

    def test_obs_cuts_also_when_the_installed_vswitcher_does_not_come_back(self):
        name, obstacle = self.release(), self.rig / "no-reload"
        code, said = self.run_it(f"r.LOOK = 'touch {obstacle}'; r.HOLD_S = 5", "release", name)
        self.assertEqual((code, self.cuts()), (1, "obs"), said)
        self.assertIn("the installed vswitcher is not back", said)
        # The guard begins all of it again, also what was done already.
        obstacle.unlink()
        until = time.monotonic() + 25
        while (self.rig / "shm/before").exists() and time.monotonic() < until:
            time.sleep(0.1)
        self.assertIn("start vswitcher-server.service", (self.rig / "asked").read_text())

    def test_obs_does_not_wait_for_the_installed_vswitcher(self):
        """It may never answer, and the guard has only so long until the strih may be somebody else's."""
        release = self.release()
        self.assertEqual(self.run_it("r.LOOK = 'true'", "release", release)[0], 0)
        # The last ones first: the release under test starts its own server too.
        asked = (self.rig / "asked").read_text().splitlines()[::-1]
        self.assertGreater(asked.index("strih-cutter obs"), asked.index("--user start vswitcher-server.service"))
        (self.rig / "asked").write_text("")
        (self.rig / "never-a-server").touch()
        code, said = self.run_it("r.LOOK = 'true'; r.HOLD_S = 5", "release", release)
        self.assertEqual((code, self.cuts()), (1, "obs"), said)
        self.assertIn("the installed vswitcher is not back", said)
        # It cuts, so nobody switches it again and again.
        self.assertEqual((self.rig / "asked").read_text().count("strih-cutter obs"), 1)

    def test_a_page_that_does_not_work_is_a_failure(self):
        code, said = self.run_it("r.LOOK = 'true'", "release", self.release(), PAGE="1")
        self.assertEqual(code, 1, said)
        self.assertIn("the page at http://strih.lan:8780: playwright test --config rig.config.ts", said)
        self.assertEqual(self.cuts(), "obs")

    def test_the_browsers_have_all_the_time_that_is_left(self):
        code, said = self.run_it("r.LOOK = 'true'; r.PRESS_S = 1", "release", self.release(), PRESSES="3")
        self.assertEqual(code, 0, said)
        self.assertNotIn("took too long", said)

    def test_a_spare_picture_on_another_port_is_said(self):
        code, said = self.run_it("r.LOOK = 'true'", "release", self.release(), SPARE_PEER="10.0.0.9")
        self.assertEqual(code, 1, said)
        self.assertIn("Zaloha kamera", said)
        self.assertEqual(self.cuts(), "obs")

    def test_a_spare_picture_that_nobody_took_before_is_not_awaited(self):
        code, said = self.run_it("r.LOOK = 'true'", "release", self.release(), SPARE_BEFORE="10.0.0.9", SPARE_PEER="10.0.0.9")
        self.assertEqual((code, self.cuts()), (0, "obs"), said)
        self.assertNotIn("Zaloha kamera", said)

    def off(self, *parts):
        """What systemd says of those that are disabled."""
        lines = [f"{part}.service disabled enabled\n" for part in ("vswitcher-output@", *parts)]
        (self.rig / "disabled").write_text("".join(lines))
        self.addCleanup((self.rig / "disabled").unlink)

    def test_a_part_that_is_off_on_the_box_is_not_tried(self):
        (self.rig / "cuts").write_text("vswitcher")
        self.off("vswitcher-live", "vswitcher-view")
        # Somebody has started this one by hand.
        (self.rig / "vswitcher-live.service").write_text(str(os.getpid()))
        units = self.rig / "run/systemd/user.control"
        code, said = self.run_it(f"r.LOOK = 'ls {units}'", "release", self.release())
        self.assertEqual((code, self.cuts()), (0, "vswitcher"), said)
        self.assertIn("vswitcher-live.service", said)
        self.assertNotIn("vswitcher-view.service", said)
        asked = (self.rig / "asked").read_text()
        self.assertRegex(asked, r"--user start vswitcher-live.service vswitcher-media.service")
        self.assertNotRegex(asked, r"--user start .*vswitcher-view")

    def test_everything_is_tried_when_obs_cuts(self):
        # The switch to OBS disables every part.
        self.off(*rig_release.PARTS)
        units = self.rig / "run/systemd/user.control"
        code, said = self.run_it(f"r.LOOK = 'ls {units}'", "release", self.release())
        self.assertEqual((code, self.cuts()), (0, "obs"), said)
        for part in rig_release.PARTS:
            self.assertIn(f"{part}.service", said)

    def test_the_window_with_the_page_is_not_stopped(self):
        """It is a unit of mediabox in Poprad, `vswitcher-page-app.service`."""
        code, said = self.run_it("r.LOOK = 'true'", "release", self.release())
        self.assertEqual(code, 0, said)
        asked = (self.rig / "asked").read_text()
        self.assertRegex(asked, r"--user stop vswitcher-engine.service .*vswitcher-output@\*.service .*vswitcher-view.service")
        self.assertNotRegex(asked, r"--user stop .*vswitcher-\*")

    def test_a_spare_picture_that_cannot_be_read_does_not_keep_the_strih(self):
        code, said = self.run_it("r.LOOK = 'true'", "release", self.release(), VSW_RIG_STREAM="stream-snv.invalid")
        self.assertEqual((code, self.cuts()), (1, "obs"), said)
        self.assertIn("Zaloha kamera", said)
        self.assertNotIn("not put back", said)

    def test_nobody_presses_the_page_after_a_look_that_failed(self):
        code, said = self.run_it("r.LOOK = 'false'", "release", self.release())
        self.assertEqual((code, self.cuts()), (1, "obs"), said)
        self.assertNotIn("the page at", said)

    def test_a_lease_that_nobody_takes_back_at_first_is_offered_again(self):
        self.gives_back = [0, 500, "breaks off", 200]
        code, said = self.run_it()
        self.assertEqual((code, self.names()[-4:]), (0, ["release"] * 4), said)
        self.assertIn("the lease is given back", said)

    def test_a_lease_that_nobody_takes_back_is_said_and_fails_no_test(self):
        self.gives_back = [500]
        code, said = self.run_it()
        self.assertEqual(code, 0, said)
        self.assertIn("THE LEASE WAS NOT GIVEN BACK", said)

    def test_a_release_for_which_too_little_time_is_left_does_not_cut(self):
        code, said = self.run_it("r.TEST_S = 470", "release", self.release())
        self.assertEqual((code, self.cuts()), (3, "obs"), said)
        self.assertIn("no time is left", said)
        self.assertNotIn("vswitcher.target", (self.rig / "asked").read_text())

    def test_what_the_operator_switches_before_the_release_stays(self):
        late = ("real = r.release\ndef late(*what):\n"
                "    pathlib.Path(os.environ['RIG'], 'cuts').write_text('vswitcher')\n"
                "    return real(*what)\nr.release = late")
        code, said = self.run_it(late, "release", self.release())
        self.assertEqual((code, self.cuts(), self.note.exists()), (1, "vswitcher", False), said)
        self.assertIn("somebody else has switched meanwhile: obs cut, and now vswitcher", said)

    def test_a_release_with_other_bytes_does_not_cut(self):
        name = self.release()
        (self.rig / "vswitcher-v9.9.9/SHA256SUMS").write_text(f"{'0' * 64}  systemd/vswitcher.target\n")
        subprocess.run(["tar", "--create", "--zstd", "--file", name, "vswitcher-v9.9.9"], check=True, cwd=self.rig)
        code, said = self.run_it("r.LOOK = 'true'", "release", name)
        self.assertEqual(code, 1, said)
        self.assertIn("did not begin to cut", said)

    def test_a_live_event_is_left_alone(self):
        for self.live, why in ((True, "an event is live"), (None, "does not say")):
            code, said = self.run_it()
            self.assertEqual((code, self.calls), (3, []), said)
            self.assertIn(why, said)

    def test_the_hours_of_an_event_are_left_alone(self):
        # Its time is over the hour before, and it is kept for an hour more.
        start, end = (rig_test.now() - datetime.timedelta(seconds=before) for before in (7200, 1800))
        self.plan["plan"].append(slot(f"{start:%Y-%m-%d}", (f"{start:%H:%M}", f"{end:%H:%M}", "Sunday service")))
        code, said = self.run_it()
        self.assertEqual((code, self.calls), (3, []), said)
        self.assertIn("Sunday service", said)

    def test_a_service_that_comes_before_the_lease_ends_is_enough(self):
        code, said = self.run_it("r.service = lambda at, days: 'soon' if at > r.now() + r.datetime.timedelta(seconds=800) else ''")
        self.assertEqual((code, self.calls), (3, []), said)

    def test_a_plan_that_says_stop_or_nothing_leaves_the_strih_alone(self):
        whole = self.plan
        days = [f"{rig_test.now():%A}".lower()]
        for self.plan in ([], whole | {"stop": True}, whole | {"now": None}, whole | {"plan": None}, whole | {"plan": []},
                          whole | {"now": time.time() - 2 * 86400}, whole | {"now": time.time() + 2 * 86400},
                          whole | {"plan": [{"slot": "sunday"}]}, whole | {"plan": [{"slot": days[0], "events": None}]}, whole | {"plan": [slot(*days, (None, "07:00", "No time"))]},
                          *({key: whole[key] for key in whole if key != left_out} for left_out in whole)):
            code, said = self.run_it()
            self.assertEqual((code, self.calls), (3, []), said)
            self.assertIn("Not run", said)
        code, said = self.run_it(RIG_PLAN_AT="http://127.0.0.1:1/plan")
        self.assertEqual((code, self.calls), (3, []), said)
        self.assertIn("the plan of the events was not read", said)

    def test_the_strih_in_poprad_is_tried_in_the_same_way(self):
        # Nothing there takes the program over NDI as a spare picture, and the intercom has the two halves of core 0.
        there = {"CORES": "2-7,10-15", "SPARE_PEER": "10.0.0.9"}
        code, said = self.run_it("r.LOOK = 'true'", "release", self.release(), at="pp", **there)
        self.assertEqual((code, self.cuts()), (0, "obs"), said)
        self.assertIn("the page at http://10.76.8.202:8780", said)
        self.assertEqual(self.calls[0][1]["resources"], "strih-pp,stream-pp")
        code, said = self.run_it(at="pp", **there)
        self.assertEqual((code, self.calls[-1][0]), (0, "release"), said)
        self.assertIn("strih-pp", [call[1].get("resources") for call in self.calls])

    def test_a_recording_is_left_alone(self):
        (self.rig / "cuts").write_text("vswitcher")
        self.camera = True
        self.assertIn("vswitcher records", self.run_it()[1])
        (self.rig / "cuts").write_text("obs")
        self.program(43, "obs-ffmpeg-mux", "/srv/_REC/service.mkv")
        code, said = self.run_it()
        self.assertEqual(code, 3, said)
        self.assertIn("OBS records", said)
        self.assertEqual(self.left_there(), ["rig_box.py"])
        self.assertEqual((self.cuts(), self.names()[-1]), ("obs", "release"))

    def test_a_stream_is_left_alone(self):
        for what, why in (("Streaming", "OBS streams"), ("Recording", "OBS records")):
            begins, ends = (f"10:00:01.000: ==== {what} {how} {'=' * 47}\n" for how in ("Start", "Stop"))
            for lines, code in ((begins, 3), (begins + ends, 0), (begins + ends + begins, 3)):
                self.log.write_text(lines)
                ran, said = self.run_it()
                self.assertEqual((ran, self.cuts(), why in said), (code, "obs", code == 3), said)

    def test_an_obs_whose_log_is_not_there_is_in_use(self):
        (self.rig / "proc/42/fd/1").unlink()
        code, said = self.run_it()
        self.assertEqual(code, 3, said)
        self.assertIn("its log was not found", said)

    def test_a_file_that_is_closed_meanwhile_is_not_open(self):
        with mock.patch.object(rig_box.os, "readlink", side_effect=[FileNotFoundError, "/srv/other"]):
            self.assertEqual(rig_box.files(self.rig / "proc/42"), ["/srv/other"])

    def test_a_program_that_ends_meanwhile_is_none(self):
        (self.rig / "proc/41/comm").mkdir(parents=True)
        code, said = self.run_it()
        self.assertEqual(code, 0, said)

    def test_an_obs_that_cannot_be_read_is_in_use(self):
        (self.rig / "proc/42/comm").write_text("another\n")
        code, said = self.run_it()
        self.assertEqual(code, 3, said)
        self.assertIn("its program was not found", said)


class Looks(unittest.TestCase):
    def test_what_is_not_there_is_named(self):
        state = {"sources": [{"id": "bible", "address": "http://a/", "signal": "lost"}, {"id": "cam7", "signal": "off"},
                             {"id": "presenter", "address": "http://b/", "signal": "ok"}],
                 "ndi": {"program": {"name": "2ME PGM", "on": True, "signal": "off"},
                         "crew": {"name": "interkom", "on": False, "signal": "off"}},
                 "sound": {"signal": "lost"}, "alerts": [{"text": "Cam 6 nemá obraz"}]}
        self.assertEqual(rig_release.said(state, [{"camera": "cam2", "signal": "ok"}, {"camera": "cam3", "signal": "late"}]),
                         ["cam3 is late", "bible is lost", "NDI 2ME PGM is off", "the sound is lost", "Cam 6 nemá obraz"])

    def test_what_the_engine_says_without_a_card_is_known(self):
        engine = (HERE.parent / "crates/vs-engine/src/mixing.rs").read_text()
        for line in rig_release.BY_PROCESSOR:
            self.assertIn(line, engine)

    def test_every_camera_is_looked_at_and_no_more_at_once_than_the_server_gives(self):
        server = (HERE.parent / "crates/vs-server/src/live.rs").read_text()
        self.assertIn(f"const CAMERAS: usize = {rig_release.AT_ONCE};", server)
        self.assertEqual(rig_release.turns(["cam1", "cam4", "cam6", "cam7"]),
                         [["cameras/cam1", "cameras/cam4", "cameras/cam6"], ["cameras/cam7"]])

    def test_a_page_takes_a_live_picture_as_a_browser_does(self):
        def picture(number: int, size: int) -> bytes:
            word = bytes([1, 1, 0, 1]) + bytes(4) + number.to_bytes(8, "little") + bytes(size - 16)
            count = len(word)
            return (bytes([0x82, count]) if count < 126 else b"\x82\x7e" + count.to_bytes(2, "big") if count < 1 << 16
                    else b"\x82\x7f" + count.to_bytes(8, "big")) + word

        words = [b"\x82\x03\x02\x01\x05", picture(1, 100), picture(2, 60_000), picture(3, 100_000)]
        heard = b""
        with socket.create_server(("127.0.0.1", 0)) as server:
            page = rig_release.Page(f"http://127.0.0.1:{server.getsockname()[1]}", 8_000_000, "cameras/cam4")
            begun = time.monotonic()
            line = server.accept()[0]
            line.settimeout(10)
            with line, line.makefile("rb") as asked:
                self.assertEqual(asked.readline(), b"GET /api/v1/cameras/cam4/live HTTP/1.1\r\n")
                while asked.readline() != b"\r\n":
                    pass
                line.sendall(b"HTTP/1.1 101 Switching Protocols\r\n\r\n" + b"".join(words))
                heard = asked.read(4 * 15)
                took = time.monotonic() - begun
                self.assertEqual(page.lately(), 3)
                came = page.close()
        # It has seen 0, which says that it answers, and then each picture.
        self.assertEqual(heard, b"".join(b"\x82\x89\0\0\0\0S" + bytes([number]) + bytes(7) for number in range(4)))
        self.assertEqual(came, 3)
        # 160 KB at 8 Mbit/s.
        self.assertGreater(took, 0.15)

    def test_nothing_is_cut_without_all_of_it(self):
        with tempfile.NamedTemporaryFile() as note, mock.patch.multiple(
                rig_release, NOTE=Path(note.name), HOME=mock.Mock(**{"glob.return_value": iter([Path("vswitcher-v1-x.tar.zst")])}),
                ask=mock.Mock(return_value={"version": "1"}), wait=mock.Mock(return_value=["cam7 is off"]),
                beside_nothing=mock.DEFAULT, post=mock.DEFAULT) as fake:
            fake["beside_nothing"].return_value = []
            self.assertEqual(rig_release.look(), 1)
        fake["beside_nothing"].assert_called_once_with()
        fake["post"].assert_not_called()

    def test_a_program_that_waits_for_what_has_nothing_to_show_is_named(self):
        desktop = ("Screen 0: minimum 8 x 8\nHDMI-0 disconnected (normal)\nDP-0 disconnected (normal)\nHDMI-1 disconnected\n"
                   "DP-2 connected primary 1920x1080+0+0\nDP-1 disconnected 1920x1080+1920+0\nDP-3 disconnected (normal)\n")
        runs, posts = [], []

        def run(command, **_):
            runs.append(" ".join(command[2:]))
            return mock.Mock(stdout=desktop)

        slow, nobody = "the longest picture took 26.0 ms", "the longest picture took None ms"
        for missed, took, bad in (((2, 2), 25.0, []), ((2, 4), 4.0, ["slots without a program: 2 before, 4 after"]),
                                  ((2, 2), 26.0, [slow]),
                                  ((None, None), None, ["slots without a program: None before, None after", nobody])):
            runs.clear(), posts.clear()
            with (mock.patch.object(rig_release.subprocess, "run", run), mock.patch.object(rig_release.time, "sleep") as sleep,
                  mock.patch.multiple(rig_release, outputs=lambda: ["vswitcher-output@HDMI-0.service"], longest=lambda _, took=took: took,
                                      missed=mock.Mock(side_effect=missed), post=lambda *asked: posts.append(asked))):
                self.assertEqual(rig_release.beside_nothing(), bad)
            sleep.assert_called_once_with(rig_release.OFF_S)
            screens = " ".join(f"vswitcher-output@{one}.service" for one in ("DP-0", "HDMI-1", "DP-3"))
            self.assertEqual(runs[1:], [f"start {screens}", f"stop {screens}"])
            # The sources are gone again: they are not a part of what is looked at next.
            names = [f"sources/nobody-{number}" for number in range(3)]
            self.assertEqual([asked[0] for asked in posts], names * 2)
            self.assertEqual([asked[2] for asked in posts], ["PUT"] * 3 + ["DELETE"] * 3)
        runs.clear()
        refused = [None, rig_release.urllib.error.HTTPError("", 409, "full", {}, None), None]
        with (mock.patch.object(rig_release.subprocess, "run", run), mock.patch.object(rig_release, "outputs", list),
              mock.patch.object(rig_release, "missed", return_value=2), mock.patch.object(rig_release, "post", side_effect=refused) as post):
            self.assertEqual(rig_release.beside_nothing(), ["a source that is off is refused: HTTP Error 409: full"])
        self.assertEqual([asked.args[2] for asked in post.mock_calls], ["PUT", "PUT", "DELETE"])
        self.assertNotIn("start", " ".join(runs))
        with (mock.patch.object(rig_release.subprocess, "run", return_value=mock.Mock(stdout="DP-2 connected\n")),
              mock.patch.object(rig_release, "outputs", list)):
            self.assertEqual(rig_release.beside_nothing(), ["there is no connector without a screen"])

    def counts(self, received=0, lost=0, gaps=0, missed=2):
        return {"cameras": {"cam2": {"way": "jpeg-xs", "received": received, "lost": lost, "damaged": 0, "repeated": 0},
                            # Over NDI some counts are not there.
                            "cam7": {"way": "ndi", "received": received // 2, "repeated": received // 2}},
                "sound": {"lost": 0, "gaps": gaps, "underruns": 0}, "missed": missed}

    def test_what_went_missing_is_named(self):
        self.assertEqual(rig_release.lost(self.counts(), self.counts(300), 10), [])
        self.assertEqual(rig_release.lost(self.counts(), self.counts(300, 1, 2, 3), 10),
                         ["cam2: lost 0 -> 1", "sound: gaps 0 -> 2", "the program missed 1 slots"])
        self.assertEqual(rig_release.lost(self.counts(), self.counts(200), 10), ["cam2: only 200 pictures in 10 s"])

    def test_the_longest_picture_is_one_of_the_last_seconds(self):
        told = {"seconds": [{"longestMs": ms, "missed": 0} for ms in (33.9, 5.0, 6.4, 5.5)]}
        with mock.patch.object(rig_release, "ask", return_value=told):
            self.assertEqual([rig_release.longest(seconds) for seconds in (0.3, 1.2, 2.1, 7.9)], [6.4, 6.4, 33.9, 33.9])
        for nothing in ({"return_value": {"seconds": []}}, {"side_effect": OSError("refused")}):
            with mock.patch.object(rig_release, "ask", **nothing):
                self.assertIsNone(rig_release.longest(7))

    def test_a_part_that_does_not_come_back_or_not_stay_is_named(self):
        for pids, bad in ((["7", "8", "8", "8"], []), (["7", "7", "7", "7"], ["a.service does not run"]),
                          (["7", "0", "0", "0"], ["a.service does not run"]), (["7", "8", "8", "9"], ["a.service does not stay"])):
            with (mock.patch.object(rig_release, "pid", side_effect=pids), mock.patch.object(rig_release, "COMES_S", 0),
                  mock.patch.object(rig_release, "counts", return_value={"missed": 0}),
                  mock.patch.object(rig_release.subprocess, "run"), mock.patch.object(rig_release.time, "sleep"),
                  mock.patch.object(rig_release.time, "monotonic", side_effect=[0, 99])):
                self.assertEqual(rig_release.kill("a.service", list), bad, pids)

    def test_a_program_that_stands_while_another_part_is_killed_is_named(self):
        for part, counts, bad in (("a.service", (4, 4), []), ("a.service", (4, 9), ["slots without a program: 4 before, 9 after"]),
                                  # Nobody answers any more, and the report goes on.
                                  ("a.service", (4, None), ["slots without a program: 4 before, None after"]), ("a.service", (None, None), []),
                                  # It counts from the beginning again.
                                  ("vswitcher-engine.service", (4, 1), [])):
            missed = [OSError("refused") if count is None else {"missed": count} for count in counts]
            with (mock.patch.object(rig_release, "pid", side_effect=["7", "8", "8", "8"]), mock.patch.object(rig_release, "COMES_S", 0),
                  mock.patch.object(rig_release, "counts", side_effect=missed), mock.patch.object(rig_release.subprocess, "run"),
                  mock.patch.object(rig_release.time, "sleep"), mock.patch.object(rig_release.time, "monotonic", side_effect=[0, 99])):
                self.assertEqual(rig_release.kill(part, list), bad, part)

    def test_what_the_operator_does_not_get_to_know_is_bad(self) -> None:
        told = {"seconds": [{"longestMs": 0.0, "missed": 0}, {"longestMs": 6.5, "missed": 0}], "missed": 2,
                "cameras": [{"camera": "cam2", "reserveMs": 0, "lostInHour": 0}, {"camera": "cam3", "lostInHour": 0}],
                "computer": {"clockLocked": False, "cardPercent": 0, "cardCelsius": 48, "processorPercent": 20, "processorCelsius": 57,
                             "memoryPercent": 35}}
        self.assertEqual(rig_release.untold(told, ["cam2"], 2), [])
        bad = {**told, "seconds": told["seconds"][:1], "computer": {"processorPercent": 20}}
        self.assertEqual(rig_release.untold(bad, ["cam2", "cam3", "cam5"], 3),
                         ["no clockLocked", "no cardPercent", "no cardCelsius", "no processorCelsius", "no memoryPercent", "no reserve of cam3",
                          "no reserve of cam5", "no time of a picture", "2 missed slots, and the state says 3"])

    def test_a_quality_that_is_not_the_one_in_the_journal_is_named(self) -> None:
        def came(name: str, fps: str, mbps: str) -> str:
            return f"INFO grid_source::jxs: {name}: jxs recv: fps={fps} frames=150 datagrams=243316 mbps={mbps} dup=0"

        def went(bits: int) -> str:
            return f"INFO camera_box_jxs::jxs_send::handoff: jxs send: fps=30.0 bpp={bits} auto=on"

        engine = "\n".join((went(4), came("cam2", "30.00", "497.7"), came("cam3", "29.99", "311.0"), came("cam3", "29.99", "373.2"),
                            went(6), came("cam5", "0.00", "0.0"), went(7), "INFO it is on"))
        self.assertEqual(rig_release.qualities(engine), {"stream": [4, 6, 7], "cam2": [8], "cam3": [5, 6]})
        grade = {"bitsPerPixel": 8, "lowestInHour": 4}
        told = {"cameras": [{"camera": "cam2", "quality": grade}, {"camera": "cam3", "quality": {**grade, "bitsPerPixel": 5}},
                            {"camera": "cam5"}], "stream": {"address": "a:1", "quality": {**grade, "bitsPerPixel": 6}}}
        self.assertEqual(rig_release.ungraded(told, engine), [])
        bad = {"cameras": [{"camera": "cam2"}, {"camera": "cam3", "quality": grade}], "stream": {"address": "a:1", "quality": grade}}
        self.assertEqual(rig_release.ungraded(bad, engine), ["stream: told 8, written [6, 7]", "cam2: told None, written [8]",
                                                             "cam3: told 8, written [5, 6]"])
        # The words of the journal may change, and then nothing would be compared.
        self.assertEqual(rig_release.ungraded(told, went(6)), ["the journal says nothing of cam2", "the journal says nothing of cam3"])
        self.assertEqual(rig_release.ungraded(told, engine.replace("send", "sent")), ["the journal says nothing of stream"])

    def test_a_hole_in_a_recording_is_found(self):
        pictures = [n / 30 for n in range(301)]
        self.assertEqual(rig_release.holes(pictures[::-1], [0, 10], 10), [])
        self.assertEqual(rig_release.holes(pictures[:60] + pictures[61:], [0, 10], 10), ["a hole of 0.067 s at 1.967"])
        self.assertEqual(rig_release.holes(pictures, [0, 8], 10), ["the picture ends at 10.00 and the sound at 8.00"])
        self.assertEqual(rig_release.holes(pictures, [0, 10], 20), ["it is only 10.0 s long"])
        self.assertEqual(rig_release.holes(pictures, [], 10), ["it has no sound"])
        self.assertEqual(rig_release.holes([], [0], 10), ["it has no picture"])

    def test_the_pictures_that_come_to_a_page_are_counted(self):
        asked: list[bytes] = []
        word = b"\x82\x10\1" + bytes(15)

        class Live(socketserver.StreamRequestHandler):
            def handle(self):
                asked.extend(iter(self.rfile.readline, b"\r\n"))
                self.wfile.write(b"HTTP/1.1 101 Switching Protocols\r\n\r\n")
                self.wfile.write(word * (40 if gives else 4))
                self.rfile.read()

        with socketserver.ThreadingTCPServer(("127.0.0.1", 0), Live) as server:
            threading.Thread(target=server.serve_forever, daemon=True).start()
            for gives in (True, False):
                with mock.patch.object(rig_release, "AT", f"http://127.0.0.1:{server.server_address[1]}"):
                    self.assertEqual(rig_release.unseen("views/multiview", "cameras/cam4"), [] if gives else
                                     ["only 4 pictures of views/multiview in 2 s", "only 4 pictures of cameras/cam4 in 2 s"])
            server.shutdown()
        self.assertIn(b"GET /api/v1/views/multiview/live HTTP/1.1\r\n", asked)
        self.assertIn(b"GET /api/v1/cameras/cam4/live HTTP/1.1\r\n", asked)
        self.assertIn(b"Upgrade: websocket\r\n", asked)

    def test_the_journal_says_who_draws_the_pages(self):
        card, processor = (f"vswitcher/page-bible-1 is offered, drawn by {who}" for who in ("the card", "the processor"))
        self.assertEqual(rig_release.not_by_the_card(f"vswitcher-pages 1.12.7 draws\n{card}\n{card}\n"), [])
        self.assertEqual(rig_release.not_by_the_card(f"{card}\n{processor}\n"), [processor])
        self.assertEqual(rig_release.not_by_the_card("vswitcher-pages 1.12.7 draws\n"), ["no page was offered"])

    def test_a_program_that_left_its_service_is_named(self):
        slice_ = "0::/user.slice/user-1000.slice/user@1000.service/app.slice"
        pages = "vswitcher-pages.service"
        self.assertEqual(rig_release.not_in_its_service(pages, f"{slice_}/{pages}\n"), [])
        screen = "vswitcher-output@HDMI-1.service"
        self.assertEqual(rig_release.not_in_its_service(screen, f"{slice_}/app-vswitcher\\x2doutput.slice/{screen}\n"), [])
        # Where Chromium took the program on strih-snv (vstack#218).
        scope = f"{slice_}/app-org.chromium.Chromium-840668.scope"
        self.assertEqual(rig_release.not_in_its_service(pages, f"{scope}\n"), [f"{pages} is in {scope}"])
        self.assertEqual(rig_release.not_in_its_service(pages, rig_release.place("0")), [f"{pages} is in no place, it does not run"])
        self.assertTrue(rig_release.place(str(os.getpid())).startswith("0::/"))
        with mock.patch.object(Path, "read_text", side_effect=ProcessLookupError):
            self.assertEqual(rig_release.place("1"), "no place, it does not run")

    def test_no_unit_of_a_release_names_an_installed_folder(self):
        for unit in (HERE.parent / "systemd").glob("vswitcher*.service"):
            if unit.name not in ("vswitcher-sim.service", "vswitcher-tray.service"):
                moved = rig_release.moved(unit.read_text())
                self.assertNotIn("%h/.local", moved, unit.name)
                self.assertNotIn("${FOLDER}", moved, unit.name)

    def test_the_recordings_need_no_room_for_hours(self):
        moved = rig_release.moved((HERE.parent / "systemd/vswitcher-media.service").read_text())
        here = f"ExecStart=/usr/bin/env VSWITCHER_PROGRAM_HOURS=0 {rig_release.HOME}/release/bin/vswitcher-media "
        self.assertIn(here, moved)


class Services(unittest.TestCase):
    def kept(self, plan: list[dict], times: dict[str, bool], house: str = "snv") -> None:
        for at, kept in times.items():
            got = {"now": when(at).timestamp(), "stop": False, "plan": plan}
            self.assertEqual(bool(rig_test.service(when(at), rig_test.kept(got, rig_test.VENUES[house]))), kept, at)

    def test_the_strih_is_kept_for_an_event(self):
        # One in the afternoon has it from noon on, one in the morning from the evening before.
        self.kept([THURSDAY, SUNDAY], {
            "2027-01-07 11:59": False, "2027-01-07 12:00": True, "2027-01-07 21:59": True, "2027-01-07 22:00": False,
            "2027-01-09 19:59": False, "2027-01-09 20:00": True, "2027-01-10 13:59": True, "2027-01-10 14:00": False,
            "2027-01-13 18:00": False})

    def test_a_day_with_an_event_of_its_own_is_kept_from_its_beginning(self):
        # It ends with the day, and the next one is another year.
        self.kept([THURSDAY, SUNDAY, slot("2026-12-31", ("17:00", "00:00", "New Year service"))], {
            "2026-12-30 23:59": False, "2026-12-31 00:00": True, "2026-12-31 23:59": True, "2027-01-01 00:59": True,
            "2027-01-01 01:00": False})
        self.kept([THURSDAY, SUNDAY, slot("2027-01-06", ("09:00", "11:00", "Epiphany"))], {
            "2027-01-05 19:59": False, "2027-01-05 20:00": True, "2027-01-06 11:59": True, "2027-01-06 12:00": False})

    def test_an_event_of_every_week_that_ends_after_midnight_has_its_hour_too(self):
        self.kept([slot("friday", ("20:00", "00:30", "Night of worship"))], {
            "2027-01-09 01:29": True, "2027-01-09 01:30": False})

    def test_the_strih_is_kept_between_two_events_of_a_day(self):
        self.kept([slot("saturday", ("18:00", "20:00", "Evening"), ("08:00", "10:00", "Morning")), slot("sunday")], {
            "2027-01-08 19:59": False, "2027-01-08 20:00": True, "2027-01-09 12:00": True, "2027-01-09 20:59": True,
            "2027-01-09 21:00": False})

    def test_an_event_that_was_cancelled_keeps_nobody_away(self):
        self.kept([THURSDAY, SUNDAY, slot("2027-01-07")], {
            "2027-01-07 18:00": False, "2027-01-08 00:30": False, "2027-01-10 09:00": True, "2027-01-14 18:00": True})

    def test_a_service_that_the_plan_has_lost_is_known_here(self):
        self.kept([SUNDAY], {"2027-01-07 16:30": True, "2027-01-06 16:30": False})
        self.kept([THURSDAY], {"2027-01-09 21:00": True, "2027-01-10 07:30": True})
        self.kept([SUNDAY], {"2027-01-06 16:30": True, "2027-01-07 16:30": False}, "pp")
        self.kept([slot("wednesday")], {"2027-01-10 07:30": True}, "pp")
        # Who has moved it for good reads where the old hours come from.
        got = {"now": when("2027-01-07 16:30").timestamp(), "stop": False, "plan": [SUNDAY]}
        self.assertIn("by rig_test.py", rig_test.service(when("2027-01-07 16:30"), rig_test.kept(got, rig_test.VENUES["snv"])))

    def test_the_day_is_the_one_of_the_answer(self):
        # Asked in the last second of a year, and answered in the next one.
        got = {"now": when("2027-01-01 00:00").timestamp(), "stop": False,
               "plan": [slot("2026-12-31", ("17:00", "00:00", "New Year service"))]}
        self.assertTrue(rig_test.service(when("2026-12-31 23:59"), rig_test.kept(got, rig_test.VENUES["snv"])))
        self.assertTrue(rig_test.service(when("2027-01-01 00:14"), rig_test.kept(got, rig_test.VENUES["snv"])))

    def test_each_house_is_judged_by_its_own_plan_and_its_own_stream(self):
        got = json.dumps({"now": when("2027-01-12 10:00").timestamp(), "stop": False, "plan": [THURSDAY, SUNDAY]})
        for house, way, stream in (("snv", [], "http://stream-snv.lan:8910"),
                                   ("pp", ["--resolve", "dcontroller.newlevel.media:443:10.76.8.205"], "http://10.76.8.204:8910")):
            with (mock.patch.object(rig_test.subprocess, "run", return_value=mock.Mock(stdout=got)) as curl,
                  mock.patch.object(rig_test, "answer", return_value=(200, {"event_live": False})) as asked):
                rig_test.quiet(rig_test.VENUES[house], when("2027-01-12 10:00"))
            self.assertEqual(curl.call_args.args[0][-1 - len(way):], [*way, rig_test.PLAN])
            asked.assert_called_once_with(f"{stream}/api/status")


def when(text: str) -> datetime.datetime:
    return datetime.datetime.fromisoformat(text).replace(tzinfo=rig_test.ZONE)


def slot(day: str, *events: tuple[str | None, str, str]) -> dict:
    """What dcontroller's plan has for a weekday or a date."""
    return {"slot": day, "events": [dict(zip(("from", "to", "name"), event, strict=True)) for event in events]}


THURSDAY = slot("thursday", ("17:00", "21:00", "Thursday service"))
SUNDAY = slot("sunday", ("08:00", "13:00", "Sunday service"))


if __name__ == "__main__":
    unittest.main()
