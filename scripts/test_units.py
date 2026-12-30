"""The units of systemd that a release brings."""

import configparser
import unittest
from pathlib import Path

UNITS = Path(__file__).parent.parent / "systemd"


def section(name: str, section: str) -> dict[str, str]:
    unit = configparser.ConfigParser(strict=False, interpolation=None)
    unit.optionxform = str
    unit.read_string((UNITS / name).read_text())
    return dict(unit[section])


def service(name: str) -> dict[str, str]:
    return section(name, "Service")


class Units(unittest.TestCase):
    def test_the_pages_come_after_the_cameras_and_cannot_change_that(self):
        pages = service("vswitcher-pages.service")
        self.assertEqual(pages["Nice"], "15")
        # Chromium gives its processes the priority of the cameras when it is allowed to.
        self.assertEqual(pages["LimitNICE"], "0")

    def test_only_the_pages_have_a_priority_of_their_own(self):
        others = [unit.name for unit in UNITS.glob("vswitcher*.service") if unit.name != "vswitcher-pages.service"]
        self.assertGreaterEqual(len(others), 5)
        for name in others:
            self.assertFalse({"Nice", "LimitNICE", "CPUWeight"} & service(name).keys(), name)

    def test_a_driver_of_the_card_that_hangs_ends_whoever_uses_it(self):
        for part in ("engine", "live", "media", "output@", "pages"):
            unit = service(f"vswitcher-{part}.service")
            self.assertEqual((unit["Type"], unit["Restart"]), ("notify", "always"), part)
            self.assertLessEqual(int(unit["WatchdogSec"]), 30, part)

    def test_the_live_picture_is_taken_where_it_is_given(self):
        given = service("vswitcher-live.service")
        asked = service("vswitcher-server.service")["ExecStart"].split()
        socket = given["ExecStart"].split()[-1]
        self.assertEqual(asked[asked.index("--multiview") + 1], socket)
        self.assertTrue(socket.startswith(f"%t/{given['RuntimeDirectory']}/"), socket)

    def test_the_sound_for_the_pages_is_taken_where_it_is_given(self):
        given = service("vswitcher-media.service")
        # A unit can have several of these lines, and `service` tells the last.
        self.assertEqual(service("vswitcher-server.service")["Environment"], given["Environment"])
        self.assertTrue(given["Environment"].startswith(f"VSWITCHER_SOUND=%t/{given['RuntimeDirectory']}/"), given)

    def test_the_live_picture_does_not_run_in_an_older_version(self):
        program = service("vswitcher-live.service")["ExecStart"].split()[0]
        self.assertEqual(section("vswitcher-live.service", "Unit")["ConditionPathExists"], program)


if __name__ == "__main__":
    unittest.main()
