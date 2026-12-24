"""The way to the strih and back, on a rig of its own: a lease server, a gateway that runs everything here, and small
programs in the place of systemd and of the switch of the strih."""

import datetime
import http.server
import json
import os
import subprocess
import sys
import tempfile
import threading
import time
import unittest
from pathlib import Path

import rig_test

HERE = Path(__file__).parent

GATEWAY = """#!/usr/bin/env python3
import os, shutil, subprocess, sys
args = sys.argv[sys.argv.index("linux-strih-snv") + 1:]
here = lambda text: text.replace("/dev/shm/vsw-rig", os.environ["RIG"] + "/shm")
if args[0] == "put":
    shutil.copy(args[1], here(args[2]))
    sys.exit()
sys.exit(subprocess.run(["bash", "-c", here(args[1])]).returncode)
"""
# A unit is a file with the number of its program, and an empty file when it does not run.
SYSTEMD_RUN = """#!/usr/bin/env bash
unit=; wait=
while [[ $1 == -* ]]; do case $1 in --unit=*) unit=${1#--unit=};; --wait) wait=1;; -E) shift;; esac; shift; done
unit=$RIG/${unit%.service}.service
if [ -n "$wait" ]; then "$@" & echo $! > "$unit"; wait $!; code=$?; : > "$unit"; exit $code; fi
setsid "$@" > "$unit.log" 2>&1 & echo $! > "$unit"
"""
SYSTEMCTL = """#!/usr/bin/env bash
unit=$RIG/${!#}; pid=$(cat "$unit" 2>/dev/null); [ -n "$pid" ] || exit 3
case $2 in stop) : > "$unit"; kill "$pid" 2>/dev/null;; is-active) kill -0 "$pid" 2>/dev/null;; esac
"""
TASKSET = """#!/usr/bin/env bash
shift 2; exec "$@"
"""
CUTTER = """#!/usr/bin/env bash
[ -e "$RIG/stuck" ] && exit 1
echo "$1" > "$RIG/cuts"
"""
# In the place of the tests: they let vswitcher cut, as a test in the place of OBS does.
NEXTEST = """#!/usr/bin/env python3
import os, sys, time
open(os.environ["RIG"] + "/cuts", "w").write("vswitcher")
time.sleep(float(os.environ.get("LASTS", "0")))
sys.exit(int(os.environ.get("RESULT", "0")))
"""
PROGRAMS = {"remoteos-call": GATEWAY, "systemd-run": SYSTEMD_RUN, "systemctl": SYSTEMCTL, "taskset": TASKSET,
            "strih-cutter": CUTTER, "cargo-nextest": NEXTEST}


class Rig(unittest.TestCase):
    def setUp(self):
        folder = tempfile.TemporaryDirectory()
        self.addCleanup(folder.cleanup)
        self.rig = Path(folder.name)
        (self.rig / "bin").mkdir()
        for name, text in PROGRAMS.items():
            (self.rig / "bin" / name).write_text(text)
            (self.rig / "bin" / name).chmod(0o755)
        (self.rig / "cuts").write_text("obs")
        (self.rig / "archive.tar.zst").write_text("tests")
        self.program(42, "obs", "/srv/other")
        self.live, self.acquire, self.beat, self.calls = False, [200], 200, []
        rig = self

        class Server(http.server.BaseHTTPRequestHandler):
            def do_GET(self):
                name = self.path.split("/")[1]
                self.say(200, {"event_live": rig.live} if name == "restreamer" else
                         {"state": "on" if rig.cuts() == name else "off"})

            def do_POST(self):
                body = json.loads(self.rfile.read(int(self.headers["Content-Length"])))
                what = self.path.split("/")[-1]
                rig.calls.append((what, body, self.headers["Authorization"], rig.cuts()))
                code = 200
                if what == "acquire":
                    code = rig.acquire.pop(0) if len(rig.acquire) > 1 else rig.acquire[0]
                elif what == "heartbeat":
                    code = rig.beat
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

    def program(self, number, name, file):
        """A program with an open file, as /proc shows it."""
        folder = self.rig / f"proc/{number}"
        (folder / "fd").mkdir(parents=True)
        (folder / "comm").write_text(name + "\n")
        (folder / "fd/5").symlink_to(file)

    def run_it(self, change="", **env):
        env = os.environ | {
            "RIG": str(self.rig), "PATH": f"{self.rig}/bin:{os.environ['PATH']}", "RIG_LEASE_TOKEN": "secret\n",
            "RIG_LEASE_AT": self.at, "RIG_RESTREAMER_AT": f"{self.at}/restreamer", "VSW_RIG": f"{self.rig}/shm",
            "VSW_RIG_PROC": f"{self.rig}/proc", "VSW_RIG_VSWITCHER": f"{self.at}/vswitcher",
            "VSW_RIG_OBS": f"{self.at}/obs", "VSW_RIG_UNWOUND_S": "4"} | env
        begin = (f"import os, pathlib, sys; sys.path.insert(0, {str(HERE)!r}); import rig_test as r\n"
                 "r.ASK_S = 0.1; r.BEAT_S = 0.3; r.GRACE_S = 1; r.service = lambda at: ''\n")
        ran = subprocess.run([sys.executable, "-c", f"{begin}{change}\nsys.exit(r.main())", "card",
                              str(self.rig / "archive.tar.zst"), "--run", "run-1"],
                             env=env, capture_output=True, text=True, timeout=60, check=False)
        return ran.returncode, ran.stdout + ran.stderr

    def cuts(self):
        return (self.rig / "cuts").read_text().strip()

    def names(self):
        return [call[0] for call in self.calls]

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
        self.assertFalse((self.rig / "shm").exists())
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

    def test_when_the_job_dies_the_strih_goes_back_by_itself(self):
        code, said = self.run_it("def dies(*_):\n"
                                 "    pathlib.Path(os.environ['RIG'], 'cuts').write_text('vswitcher'); os._exit(9)\n"
                                 "r.card = dies")
        self.assertEqual((code, self.cuts()), (9, "vswitcher"), said)
        self.obs_comes_back()

    def test_what_is_not_put_back_is_said_and_the_guard_goes_on(self):
        (self.rig / "stuck").touch()
        code, said = self.run_it()
        self.assertEqual(code, 1, said)
        self.assertIn("What cut before was not put back", said)
        (self.rig / "stuck").unlink()
        self.obs_comes_back()

    def test_a_live_event_is_left_alone(self):
        for self.live, why in ((True, "an event is live"), (None, "does not say")):
            code, said = self.run_it()
            self.assertEqual((code, self.calls), (3, []), said)
            self.assertIn(why, said)

    def test_the_hours_of_a_service_are_left_alone(self):
        code, said = self.run_it("r.service = lambda at: 'a service'")
        self.assertEqual((code, self.calls), (3, []), said)

    def test_a_service_that_comes_before_the_lease_ends_is_enough(self):
        code, said = self.run_it("r.service = lambda at: 'soon' if at > r.now() + r.datetime.timedelta(seconds=800) else ''")
        self.assertEqual((code, self.calls), (3, []), said)

    def test_a_recording_is_left_alone(self):
        self.program(43, "obs", "/srv/_REC/service.mkv")
        code, said = self.run_it()
        self.assertEqual(code, 3, said)
        self.assertIn("OBS records", said)
        self.assertFalse((self.rig / "shm").exists())
        self.assertEqual((self.cuts(), self.names()[-1]), ("obs", "release"))

    def test_an_obs_that_cannot_be_read_is_in_use(self):
        (self.rig / "proc/42/comm").write_text("another\n")
        code, said = self.run_it()
        self.assertEqual(code, 3, said)
        self.assertIn("its program was not found", said)


class Services(unittest.TestCase):
    def test_the_strih_is_kept_for_them(self):
        for at, kept in (("2027-01-07 11:59", False), ("2027-01-07 12:00", True), ("2027-01-07 21:59", True),
                         ("2027-01-07 22:00", False), ("2027-01-09 19:59", False), ("2027-01-09 20:00", True),
                         ("2027-01-10 13:59", True), ("2027-01-10 14:00", False), ("2027-01-11 13:00", False),
                         # No service on that Thursday, and a whole day for the event of that Sunday.
                         ("2026-12-24 18:00", False), ("2026-12-27 20:00", True)):
            self.assertEqual(bool(rig_test.service(datetime.datetime.fromisoformat(at))), kept, at)


if __name__ == "__main__":
    unittest.main()
