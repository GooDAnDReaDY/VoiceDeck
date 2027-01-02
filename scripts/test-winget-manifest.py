#!/usr/bin/env python3
"""Tests for scripts/winget-manifest.py."""

from __future__ import annotations

import hashlib
import importlib.util
import io
import pathlib
import shutil
import sys
import tempfile
import unittest
from contextlib import redirect_stderr, redirect_stdout

# Loading the script must not leave a bytecode cache next to it.
sys.dont_write_bytecode = True
ROOT = pathlib.Path(__file__).resolve().parents[1]
SPEC = importlib.util.spec_from_file_location("winget_manifest", ROOT / "scripts" / "winget-manifest.py")
winget = importlib.util.module_from_spec(SPEC)
SPEC.loader.exec_module(winget)


def run(func, *args) -> tuple[int, str]:
    """Run a command of the script; return its exit code and stderr."""
    output, error = io.StringIO(), io.StringIO()
    try:
        with redirect_stdout(output), redirect_stderr(error):
            func(*args)
    except SystemExit as exit:
        return int(exit.code), error.getvalue()
    return 0, error.getvalue()


class WingetManifestTests(unittest.TestCase):
    def setUp(self) -> None:
        self.tmp = pathlib.Path(tempfile.mkdtemp(prefix="winget-test-"))
        self.addCleanup(shutil.rmtree, self.tmp, True)
        self.templates = self.tmp / "templates"
        shutil.copytree(ROOT / "packaging" / "winget", self.templates)
        self.installer = self.tmp / "setup.exe"
        self.installer.write_bytes(b"built installer" * 1000)
        self.other = self.tmp / "other.exe"
        self.other.write_bytes(b"another build" * 1000)
        self.digest = hashlib.sha256(self.installer.read_bytes()).hexdigest()

    def generate(self, version: str = "0.9.0") -> pathlib.Path:
        out = self.tmp / f"out-{version}"
        code, error = run(winget.generate, version, self.installer, self.templates, out)
        self.assertEqual(code, 0, error)
        return out

    def test_generate_takes_the_hash_from_the_installer(self) -> None:
        out = self.generate()
        installer = (out / winget.INSTALLER_MANIFEST).read_text(encoding="utf-8")
        self.assertIn(f"InstallerSha256: {self.digest}", installer)
        self.assertIn(
            "InstallerUrl: https://github.com/GooDAnDReaDY/VoiceDeck/releases/download/"
            "v0.9.0/VoiceDeck_0.9.0_x64-setup.exe",
            installer,
        )
        for name in winget.MANIFESTS:
            self.assertIn("PackageVersion: 0.9.0", (out / name).read_text(encoding="utf-8"))
        self.assertEqual(run(winget.check, out, self.installer, False), (0, ""))
        locale = (out / winget.LOCALE_MANIFEST).read_text(encoding="utf-8")
        self.assertEqual(winget.scalar(locale, "PrivacyUrl", winget.LOCALE_MANIFEST), winget.PRIVACY_URL)

    def test_generate_rejects_missing_privacy_url(self) -> None:
        path = self.templates / winget.LOCALE_MANIFEST
        path.write_text(
            path.read_text(encoding="utf-8").replace(f"PrivacyUrl: {winget.PRIVACY_URL}\n", ""),
            encoding="utf-8",
        )
        out = self.tmp / "no-privacy"
        code, error = run(winget.generate, "0.9.0", self.installer, self.templates, out)
        self.assertEqual(code, 1)
        self.assertIn("PrivacyUrl", error)
        self.assertFalse(out.exists())

    def test_check_rejects_missing_wrong_or_duplicate_privacy_url(self) -> None:
        out = self.generate()
        path = out / winget.LOCALE_MANIFEST
        original = path.read_text(encoding="utf-8")
        line = f"PrivacyUrl: {winget.PRIVACY_URL}\n"
        for replacement in ("", "PrivacyUrl: https://example.com/privacy\n", line * 2):
            with self.subTest(replacement=replacement):
                path.write_text(original.replace(line, replacement), encoding="utf-8")
                code, error = run(winget.check, out, self.installer, False)
                self.assertEqual(code, 1)
                self.assertIn("PrivacyUrl", error)

    def test_check_rejects_the_hash_of_another_installer(self) -> None:
        out = self.generate()
        code, error = run(winget.check, out, self.other, False)
        self.assertEqual(code, 1)
        self.assertIn("does not match the installer", error)

    def test_check_rejects_the_url_of_another_version(self) -> None:
        out = self.generate()
        path = out / winget.INSTALLER_MANIFEST
        path.write_text(
            path.read_text(encoding="utf-8").replace("v0.9.0/", "v0.8.0/"), encoding="utf-8"
        )
        code, error = run(winget.check, out, self.installer, False)
        self.assertEqual(code, 1)
        self.assertIn("InstallerUrl must be", error)

    def test_check_rejects_manifests_that_disagree_on_the_version(self) -> None:
        out = self.generate()
        path = out / winget.VERSION_MANIFEST
        path.write_text(
            path.read_text(encoding="utf-8").replace("0.9.0", "0.9.1"), encoding="utf-8"
        )
        code, error = run(winget.check, out, self.installer, False)
        self.assertEqual(code, 1)
        self.assertIn("different versions", error)

    def test_unpublished_release_is_pending_unless_required(self) -> None:
        out = self.generate()
        original = winget.download
        winget.download = lambda url: None
        try:
            self.assertEqual(run(winget.check, out, None, False), (0, ""))
            code, error = run(winget.check, out, None, True)
        finally:
            winget.download = original
        self.assertEqual(code, 1)
        self.assertIn("not published", error)

    def test_committed_manifests_are_well_formed(self) -> None:
        texts = winget.read_manifests(ROOT / "packaging" / "winget")
        versions = {winget.scalar(text, "PackageVersion", name) for name, text in texts.items()}
        self.assertEqual(len(versions), 1)
        winget.validate_privacy_url(texts[winget.LOCALE_MANIFEST])
        version = versions.pop()
        installer = texts[winget.INSTALLER_MANIFEST]
        self.assertEqual(winget.scalar(installer, "InstallerUrl", "i"), winget.installer_url(version))
        self.assertRegex(winget.scalar(installer, "InstallerSha256", "i"), winget.SHA256)


if __name__ == "__main__":
    unittest.main()
