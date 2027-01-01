#!/usr/bin/env python3
"""Tests for scripts/check-workflow-hardening.py (#704, #705)."""

from __future__ import annotations

import importlib.util
import io
import pathlib
import sys
import tempfile
import types
import unittest
from contextlib import redirect_stderr, redirect_stdout
from unittest import mock

ROOT = pathlib.Path(__file__).resolve().parents[1]
SCRIPTS = ROOT / "scripts"
SHA = "df4cb1c069e1874edd31b4311f1884172cec0e10"


def load_guard() -> types.ModuleType:
    path = SCRIPTS / "check-workflow-hardening.py"
    spec = importlib.util.spec_from_file_location("vd_workflow_hardening", path)
    if spec is None or spec.loader is None:
        raise RuntimeError(f"cannot load {path}")
    module = importlib.util.module_from_spec(spec)
    sys.modules["vd_workflow_hardening"] = module
    spec.loader.exec_module(module)
    return module


class WorkflowHardeningTests(unittest.TestCase):
    @classmethod
    def setUpClass(cls) -> None:
        cls.mod = load_guard()

    def setUp(self) -> None:
        self._tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self._tmp.cleanup)
        self.root = pathlib.Path(self._tmp.name)
        (self.root / ".github" / "workflows").mkdir(parents=True)

    def write(self, name: str, body: str) -> None:
        (self.root / ".github" / "workflows" / name).write_text(body, encoding="utf-8")

    def run_guard(self) -> tuple[int, str]:
        out, err = io.StringIO(), io.StringIO()
        with redirect_stdout(out), redirect_stderr(err):
            code = self.mod.main()
        return code, out.getvalue() + err.getvalue()

    def patched_root(self, argv: list[str]):
        return mock.patch.object(sys, "argv", ["check-workflow-hardening.py", *argv])

    def test_checkout_without_the_flag_is_reported(self) -> None:
        # #704: the step before the fix — credentials would stay in .git/config.
        self.write(
            "ci.yml",
            f"jobs:\n  build:\n    steps:\n"
            f"      - uses: actions/checkout@{SHA} # v6.0.3\n"
            f"      - run: npm ci\n",
        )
        with self.patched_root(["--root", str(self.root)]):
            code, text = self.run_guard()
        self.assertEqual(code, 1)
        self.assertIn("ci.yml:4", text)
        self.assertIn("persist-credentials: false", text)

    def test_checkout_with_the_flag_passes_in_both_step_forms(self) -> None:
        self.write(
            "ci.yml",
            f"jobs:\n  build:\n    steps:\n"
            f"      - uses: actions/checkout@{SHA} # v6.0.3\n"
            f"        with:\n"
            f"          persist-credentials: false\n"
            f"          fetch-depth: 0\n"
            f"      - name: second\n"
            f"        uses: actions/checkout@{SHA}\n"
            f"        with:\n"
            f"          persist-credentials: false\n"
            f"      - run: npm ci\n",
        )
        with self.patched_root(["--root", str(self.root)]):
            code, text = self.run_guard()
        self.assertEqual(code, 0, text)
        self.assertIn("2 checkouts", text)

    def test_the_flag_of_a_previous_step_does_not_cover_the_next_one(self) -> None:
        # A checkout that follows a hardened checkout must carry its own flag.
        self.write(
            "ci.yml",
            f"jobs:\n  build:\n    steps:\n"
            f"      - uses: actions/checkout@{SHA}\n"
            f"        with:\n"
            f"          persist-credentials: false\n"
            f"      - uses: actions/checkout@{SHA}\n"
            f"      - run: npm ci\n",
        )
        with self.patched_root(["--root", str(self.root)]):
            code, text = self.run_guard()
        self.assertEqual(code, 1)
        self.assertIn("ci.yml:7", text)

    def test_the_flag_outside_with_does_not_count(self) -> None:
        # `persist-credentials` under `env:` is an environment variable, not
        # the checkout input: the guard must still reject this step.
        self.write(
            "ci.yml",
            f"jobs:\n  build:\n    steps:\n"
            f"      - uses: actions/checkout@{SHA} # v6.0.3\n"
            f"        env:\n"
            f"          persist-credentials: false\n",
        )
        with self.patched_root(["--root", str(self.root)]):
            code, text = self.run_guard()
        self.assertEqual(code, 1)
        self.assertIn("persist-credentials: false", text)

    def test_explicit_true_is_rejected(self) -> None:
        self.write(
            "ci.yml",
            f"jobs:\n  build:\n    steps:\n"
            f"      - uses: actions/checkout@{SHA}\n"
            f"        with:\n"
            f"          persist-credentials: true\n",
        )
        with self.patched_root(["--root", str(self.root)]):
            code, text = self.run_guard()
        self.assertEqual(code, 1)

    def test_installer_tool_must_carry_a_version(self) -> None:
        install = "taiki-e/install-action@b1bff72f9b577aab3eca17ec2d85fb5926c2c457"
        self.write(
            "ci.yml",
            f"jobs:\n  audit:\n    steps:\n"
            f"      - uses: {install}\n"
            f"        with:\n"
            f"          tool: cargo-audit\n",
        )
        with self.patched_root(["--root", str(self.root)]):
            code, text = self.run_guard()
        self.assertEqual(code, 1)
        self.assertIn("not pinned to a version: cargo-audit", text)

        self.write(
            "ci.yml",
            f"jobs:\n  audit:\n    steps:\n"
            f"      - uses: {install}\n"
            f"        with:\n"
            f"          tool: cargo-audit@0.23.0 cargo-deny@0.22.3\n",
        )
        with self.patched_root(["--root", str(self.root)]):
            code, text = self.run_guard()
        self.assertEqual(code, 0, text)
        self.assertIn("2 pinned tools", text)

    def test_tag_references_are_rejected(self) -> None:
        self.write(
            "ci.yml",
            "jobs:\n  build:\n    steps:\n"
            "      - uses: actions/checkout@v6\n"
            "        with:\n"
            "          persist-credentials: false\n",
        )
        with self.patched_root(["--root", str(self.root)]):
            code, text = self.run_guard()
        self.assertEqual(code, 1)
        self.assertIn("not pinned to a commit SHA", text)

    def test_local_reusable_workflow_has_nothing_to_pin(self) -> None:
        self.write(
            "refresh.yml",
            "jobs:\n  pages:\n    uses: ./.github/workflows/pages.yml\n",
        )
        with self.patched_root(["--root", str(self.root)]):
            code, text = self.run_guard()
        self.assertEqual(code, 0, text)

    def test_repository_workflows_pass(self) -> None:
        with self.patched_root(["--root", str(ROOT)]):
            code, text = self.run_guard()
        self.assertEqual(code, 0, text)
        self.assertIn("checkouts", text)


if __name__ == "__main__":
    unittest.main()
