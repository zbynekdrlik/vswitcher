import subprocess
import tempfile
import tomllib
import unittest
from pathlib import Path

import version_check


def manifest(version: str) -> str:
    return f'[workspace.package]\nversion = "{version}"\n'


class Compare(unittest.TestCase):
    def test_a_higher_version_passes(self):
        for here in ("0.2.1", "0.3.0", "1.0.0", "0.2.10"):
            self.assertIsNone(version_check.problem(manifest(here), manifest("0.2.0")))
        self.assertIsNone(version_check.problem(manifest("0.10.0"), manifest("0.9.0")))

    def test_the_same_or_a_lower_version_fails(self):
        for here in ("0.2.0", "0.1.9"):
            found = version_check.problem(manifest(here), manifest("0.2.0"))
            self.assertIn("not above 0.2.0", found)

    def test_a_strange_version_is_an_error(self):
        with self.assertRaises(ValueError):
            version_check.version(manifest("0.2"))


class Git(unittest.TestCase):
    def setUp(self):
        directory = tempfile.TemporaryDirectory()
        self.addCleanup(directory.cleanup)
        self.root = Path(directory.name)
        self.git("init", "-q")

    def git(self, *args: str):
        who = ["-c", "user.name=t", "-c", "user.email=t@example.invalid"]
        subprocess.run(["git", *who, *args], cwd=self.root, check=True)

    def commit(self, name: str, text: str):
        (self.root / name).write_text(text, encoding="utf-8")
        self.git("add", name)
        self.git("commit", "-q", "-m", name)

    def test_a_ref_from_before_the_code_has_no_manifest(self):
        self.commit("README.md", "x")
        self.assertIsNone(version_check.manifest_at("HEAD", self.root))
        self.commit("Cargo.toml", manifest("0.1.0"))
        self.assertEqual(
            version_check.manifest_at("HEAD", self.root), manifest("0.1.0")
        )

    def test_an_unknown_ref_is_an_error(self):
        self.commit("README.md", "x")
        with self.assertRaises(subprocess.CalledProcessError):
            version_check.manifest_at("nowhere", self.root)


class Tray(unittest.TestCase):
    def test_the_icon_in_the_bar_has_the_version_of_the_other_programs(self):
        """It has a workspace of its own, and so a version of its own."""
        root = version_check.ROOT
        icon = tomllib.loads((root / "crates/vs-tray/Cargo.toml").read_text())
        here = version_check.version((root / "Cargo.toml").read_text())
        self.assertEqual(icon["package"]["version"], ".".join(map(str, here)))


if __name__ == "__main__":
    unittest.main()
