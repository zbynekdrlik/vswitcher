"""The units of systemd that a release brings."""

import configparser
import unittest
from pathlib import Path

UNITS = Path(__file__).parent.parent / "systemd"


def service(name: str) -> dict[str, str]:
    unit = configparser.ConfigParser(strict=False, interpolation=None)
    unit.optionxform = str
    unit.read_string((UNITS / name).read_text())
    return dict(unit["Service"])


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


if __name__ == "__main__":
    unittest.main()
