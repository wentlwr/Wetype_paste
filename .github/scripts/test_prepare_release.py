import os
import tempfile
import tomllib
import unittest
from contextlib import chdir
from pathlib import Path
from unittest.mock import patch

import prepare_release as release


class Versions(unittest.TestCase):
    def test_next_version(self):
        self.assertEqual(release.next_version("0.4.1", []), "0.4.1")
        self.assertEqual(release.next_version("0.4.1", ["v0.4.1"]), "0.4.2")
        tags = ["v0.4.10", "v0.4.9", "v2.0.0-rc.1", "vfoo", "test"]
        self.assertEqual(release.next_version("0.4.1", tags), "0.4.11")
        self.assertEqual(release.next_version("1.0.0", tags), "1.0.0")

    def test_stamp(self):
        original = {p: p.read_text() for p in (release.CARGO, release.LOCK, release.ANDROID)}
        with tempfile.TemporaryDirectory() as tmp, chdir(tmp):
            release.ANDROID.parent.mkdir(parents=True)
            for path, data in original.items():
                path.write_text(data)
            base = tomllib.loads(release.CARGO.read_text())["package"]["version"]
            from_code = int(original[release.ANDROID].split("versionCode = ")[1].split()[0])
            release.stamp(base, "1.2.3", 42)
            self.assertEqual(tomllib.loads(release.CARGO.read_text())["package"]["version"], "1.2.3")
            packages = tomllib.loads(release.LOCK.read_text())["package"]
            self.assertEqual([p["version"] for p in packages if p["name"] == "wetype-paste"], ["1.2.3"])
            self.assertIn('versionName = "1.2.3"', release.ANDROID.read_text())
            self.assertIn(f"versionCode = {from_code + 42}", release.ANDROID.read_text())
            release.ANDROID.write_text('versionName = "0.0.1"')
            with self.assertRaises(ValueError):
                release.stamp("1.2.3", "1.2.4", 43)

    @patch.dict(os.environ, GITHUB_EVENT_NAME="push", GITHUB_REF="refs/heads/main")
    @patch("prepare_release.git", return_value="v1.2.3")
    @patch("prepare_release.subprocess.run")
    @patch("prepare_release.stamp")
    def test_already_released(self, stamp, run, git):
        run.return_value.returncode = 0
        run.return_value.stdout = "false\n"
        release.main()
        stamp.assert_not_called()

    @patch.dict(os.environ, GITHUB_EVENT_NAME="workflow_dispatch", INPUT_TAG="main", GITHUB_REF="refs/heads/main")
    def test_dispatch_requires_a_version_tag(self):
        with self.assertRaises(ValueError):
            release.main()
