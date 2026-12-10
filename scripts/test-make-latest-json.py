#!/usr/bin/env python3
"""Tests for scripts/make-latest-json.py."""

from __future__ import annotations

import json
import pathlib
import subprocess
import sys
import tempfile
import unittest

ROOT = pathlib.Path(__file__).resolve().parents[1]
SCRIPT = ROOT / "scripts" / "make-latest-json.py"


class LatestJsonTests(unittest.TestCase):
    def test_builds_all_release_platforms(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            tmp_path = pathlib.Path(tmp)
            sigs = {}
            for name in ("setup.exe.sig", "app.AppImage.sig", "app.deb.sig"):
                path = tmp_path / name
                path.write_text(f"signature:{name}\n", encoding="utf-8")
                sigs[name] = path
            output = tmp_path / "latest.json"
            subprocess.run(
                [
                    sys.executable,
                    str(SCRIPT),
                    "--version",
                    "0.1.107",
                    "--tag",
                    "v0.1.107",
                    "--output",
                    str(output),
                    "--platform",
                    f"windows-x86_64-nsis=VoiceDeck_0.1.107_x64-setup.exe={sigs['setup.exe.sig']}",
                    "--platform",
                    f"linux-x86_64-appimage=VoiceDeck_0.1.107_amd64.AppImage={sigs['app.AppImage.sig']}",
                    "--platform",
                    f"linux-x86_64-deb=VoiceDeck_0.1.107_amd64.deb={sigs['app.deb.sig']}",
                ],
                check=True,
            )
            manifest = json.loads(output.read_text(encoding="utf-8"))
            self.assertEqual(manifest["version"], "0.1.107")
            self.assertEqual(
                set(manifest["platforms"]),
                {"windows-x86_64-nsis", "linux-x86_64-appimage", "linux-x86_64-deb"},
            )
            self.assertEqual(
                manifest["platforms"]["windows-x86_64-nsis"]["signature"],
                "signature:setup.exe.sig",
            )
            self.assertTrue(
                manifest["platforms"]["linux-x86_64-deb"]["url"].endswith(
                    "/v0.1.107/VoiceDeck_0.1.107_amd64.deb"
                )
            )

    def test_rejects_empty_signature(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            tmp_path = pathlib.Path(tmp)
            empty = tmp_path / "empty.sig"
            empty.write_text("\n", encoding="utf-8")
            output = tmp_path / "latest.json"
            result = subprocess.run(
                [
                    sys.executable,
                    str(SCRIPT),
                    "--version",
                    "0.1.107",
                    "--tag",
                    "v0.1.107",
                    "--output",
                    str(output),
                    "--platform",
                    f"windows-x86_64-nsis=setup.exe={empty}",
                ],
                capture_output=True,
                text=True,
            )
            self.assertEqual(result.returncode, 1)
            self.assertFalse(output.exists())


if __name__ == "__main__":
    unittest.main()
