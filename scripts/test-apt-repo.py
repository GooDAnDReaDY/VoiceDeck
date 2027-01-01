#!/usr/bin/env python3
"""Tests for scripts/build-apt-repo.py and scripts/verify-apt-pages.py."""

from __future__ import annotations

import datetime
import email.utils
import importlib.util
import os
import pathlib
import sys
import tempfile
import types
import unittest
from unittest import mock

ROOT = pathlib.Path(__file__).resolve().parents[1]
SCRIPTS = ROOT / "scripts"


def load_script(module_name: str, filename: str) -> types.ModuleType:
    path = SCRIPTS / filename
    spec = importlib.util.spec_from_file_location(module_name, path)
    if spec is None or spec.loader is None:
        raise RuntimeError(f"cannot load {path}")
    module = importlib.util.module_from_spec(spec)
    sys.modules[module_name] = module
    spec.loader.exec_module(module)
    return module


class BuildAptRepoTests(unittest.TestCase):
    @classmethod
    def setUpClass(cls) -> None:
        cls.mod = load_script("vd_build_apt_repo", "build-apt-repo.py")

    def test_valid_until_is_a_full_year(self) -> None:
        now = datetime.datetime(2027, 1, 1, tzinfo=datetime.timezone.utc)
        self.assertEqual(self.mod.VALID_UNTIL_DAYS, 365)
        self.assertEqual(self.mod.valid_until(now), now + datetime.timedelta(days=365))

    def test_release_emits_valid_until_365_days_ahead(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            tmp_path = pathlib.Path(tmp)
            deb = tmp_path / "VoiceDeck_0.2.14_amd64.deb"
            deb.write_bytes(b"fake deb for the layout test")
            output = tmp_path / "apt"
            fields = {
                "package": "voice-deck",
                "version": "0.2.14",
                "architecture": "amd64",
                "description": "VoiceDeck",
            }
            stanza = "\n".join(
                [
                    "Package: voice-deck",
                    "Version: 0.2.14",
                    "Architecture: amd64",
                    "Description: VoiceDeck",
                ]
            )
            before = datetime.datetime.now(datetime.timezone.utc)
            with mock.patch.object(
                self.mod, "control_fields", return_value=(fields, stanza)
            ), mock.patch.dict(os.environ, {"APT_GPG_KEY_ID": ""}), mock.patch.object(
                sys,
                "argv",
                [
                    "build-apt-repo.py",
                    "--deb",
                    str(deb),
                    "--output",
                    str(output),
                    "--unsigned",
                ],
            ):
                self.assertEqual(self.mod.main(), 0)
            after = datetime.datetime.now(datetime.timezone.utc)
            release_path = output / "dists" / "stable" / "Release"
            lines = release_path.read_text(encoding="utf-8").splitlines()
            valid = [line for line in lines if line.startswith("Valid-Until: ")]
            self.assertEqual(len(valid), 1)
            expires = email.utils.parsedate_to_datetime(valid[0].split(": ", 1)[1])
            self.assertGreaterEqual(
                expires,
                before.replace(microsecond=0) + datetime.timedelta(days=365),
            )
            self.assertLessEqual(expires, after + datetime.timedelta(days=365))


class VerifyAptPagesTests(unittest.TestCase):
    NOW = datetime.datetime(2027, 1, 1, 12, 0, tzinfo=datetime.timezone.utc)

    @classmethod
    def setUpClass(cls) -> None:
        cls.mod = load_script("vd_verify_apt_pages", "verify-apt-pages.py")

    def release_with_valid_until(self, value: datetime.datetime) -> str:
        return (
            "Suite: stable\n"
            "Valid-Until: "
            + email.utils.format_datetime(value, usegmt=True)
            + "\n"
        )

    def test_accepts_valid_until_14_days_or_more_ahead(self) -> None:
        self.mod.check_valid_until(
            self.release_with_valid_until(self.NOW + datetime.timedelta(days=14)),
            now=self.NOW,
        )
        self.mod.check_valid_until(
            self.release_with_valid_until(self.NOW + datetime.timedelta(days=365)),
            now=self.NOW,
        )

    def test_rejects_expired_valid_until(self) -> None:
        expired = self.NOW - datetime.timedelta(days=1)
        with self.assertRaises(RuntimeError) as caught:
            self.mod.check_valid_until(
                self.release_with_valid_until(expired), now=self.NOW
            )
        self.assertIn("Valid-Until", str(caught.exception))

    def test_rejects_valid_until_under_14_days(self) -> None:
        soon = self.NOW + datetime.timedelta(days=13, hours=23)
        with self.assertRaises(RuntimeError):
            self.mod.check_valid_until(
                self.release_with_valid_until(soon), now=self.NOW
            )

    def test_ignores_missing_valid_until(self) -> None:
        self.mod.check_valid_until("Suite: stable\n", now=self.NOW)

    def test_rejects_malformed_valid_until(self) -> None:
        with self.assertRaises(RuntimeError):
            self.mod.check_valid_until(
                "Suite: stable\nValid-Until: not-a-date\n", now=self.NOW
            )

    def test_verify_once_fails_on_expired_valid_until(self) -> None:
        expired = self.release_with_valid_until(
            datetime.datetime.now(datetime.timezone.utc) - datetime.timedelta(days=1)
        )
        with mock.patch.object(
            self.mod, "load_apt", return_value=b"index"
        ), mock.patch.object(
            self.mod, "verify_signed_release", return_value=expired
        ):
            with self.assertRaises(RuntimeError) as caught:
                self.mod.verify_once(
                    "",
                    None,
                    "0.2.14",
                    pathlib.Path("key.gpg"),
                    {},
                    pathlib.Path("."),
                )
        self.assertIn("Valid-Until", str(caught.exception))


if __name__ == "__main__":
    unittest.main()
