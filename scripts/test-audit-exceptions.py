#!/usr/bin/env python3
"""Tests for scripts/check-audit-exceptions.py."""

from __future__ import annotations

import datetime
import importlib.util
import io
import pathlib
import sys
import unittest
from contextlib import redirect_stderr, redirect_stdout

# Loading the script must not leave a bytecode cache next to it.
sys.dont_write_bytecode = True
ROOT = pathlib.Path(__file__).resolve().parents[1]
SPEC = importlib.util.spec_from_file_location(
    "audit_exceptions", ROOT / "scripts" / "check-audit-exceptions.py"
)
guard = importlib.util.module_from_spec(SPEC)
SPEC.loader.exec_module(guard)

TODAY = datetime.date(2026, 12, 27)
DECLARES = "# audit-exception: RUSTSEC-2026-0724 expires 2027-01-31"
WORKFLOW_OK = (
    "jobs:\n  rustsec:\n    steps:\n"
    f"      # {DECLARES}\n"
    "      - run: cargo audit --file src-tauri/Cargo.lock --ignore RUSTSEC-2026-0724\n"
)
DENY_OK = (
    "[advisories]\nversion = 2\n"
    f"{DECLARES}\n"
    'ignore = ["RUSTSEC-2026-0724"]\n\n'
    "[licenses]\nversion = 2\n"
)


class WorkflowExceptions(unittest.TestCase):
    def test_a_dated_exception_passes(self) -> None:
        self.assertEqual(guard.check_workflow(WORKFLOW_OK, TODAY), [])

    def test_the_last_declared_day_still_passes(self) -> None:
        self.assertEqual(guard.check_workflow(WORKFLOW_OK, datetime.date(2027, 1, 31)), [])

    def test_an_expired_exception_fails(self) -> None:
        problems = guard.check_workflow(WORKFLOW_OK, datetime.date(2027, 2, 1))
        self.assertEqual(len(problems), 1)
        self.assertIn("expired on 2027-01-31", problems[0])

    def test_an_undated_ignore_fails(self) -> None:
        text = "      - run: cargo audit --ignore RUSTSEC-2026-0001\n"
        problems = guard.check_workflow(text, TODAY)
        self.assertEqual(len(problems), 1)
        self.assertIn("without an", problems[0])

    def test_the_equals_form_counts_as_an_ignore(self) -> None:
        text = f"      # {DECLARES}\n      - run: cargo audit --ignore=RUSTSEC-2026-0724\n"
        self.assertEqual(guard.check_workflow(text, TODAY), [])

    def test_an_unreadable_date_fails(self) -> None:
        text = (
            "      # audit-exception: RUSTSEC-2026-0724 expires 2027-02-30\n"
            "      - run: cargo audit --ignore RUSTSEC-2026-0724\n"
        )
        problems = guard.check_workflow(text, TODAY)
        self.assertEqual(len(problems), 1)
        self.assertIn("unreadable expiry date", problems[0])

    def test_a_declaration_without_an_ignore_fails(self) -> None:
        problems = guard.check_workflow(f"      # {DECLARES}\n", TODAY)
        self.assertEqual(len(problems), 1)
        self.assertIn("no longer ignored", problems[0])

    def test_two_exceptions_are_judged_apart(self) -> None:
        text = (
            f"      # {DECLARES}\n"
            "      # audit-exception: RUSTSEC-2026-0002 expires 2026-01-01\n"
            "      - run: cargo audit --ignore RUSTSEC-2026-0724 --ignore RUSTSEC-2026-0002\n"
        )
        problems = guard.check_workflow(text, TODAY)
        self.assertEqual(len(problems), 1)
        self.assertIn("RUSTSEC-2026-0002", problems[0])


class DenyExceptions(unittest.TestCase):
    def test_a_dated_exception_passes(self) -> None:
        self.assertEqual(guard.check_deny(DENY_OK, TODAY), [])

    def test_only_the_advisories_table_counts(self) -> None:
        text = (
            "[advisories]\n"
            f"{DECLARES}\n"
            'ignore = ["RUSTSEC-2026-0724"]\n\n'
            "[licenses]\n"
            'ignore = ["RUSTSEC-2026-9999"]\n'
        )
        self.assertEqual(guard.check_deny(text, TODAY), [])

    def test_an_undated_exception_fails(self) -> None:
        problems = guard.check_deny('[advisories]\nignore = ["RUSTSEC-2026-0724"]\n', TODAY)
        self.assertEqual(len(problems), 1)
        self.assertIn("without an", problems[0])


class Command(unittest.TestCase):
    def test_exit_codes_and_output(self) -> None:
        output, error = io.StringIO(), io.StringIO()
        with redirect_stdout(output), redirect_stderr(error):
            code_ok = guard.main()
        self.assertEqual(code_ok, 0, error.getvalue())
        self.assertIn("audit exceptions ok", output.getvalue())

        bad_date = DENY_OK.replace("2027-01-31", "2026-01-01")
        original = guard.check_deny
        guard.check_deny = lambda text, today: original(bad_date, today)
        try:
            with redirect_stdout(output), redirect_stderr(error):
                code_bad = guard.main()
        finally:
            guard.check_deny = original
        self.assertEqual(code_bad, 1)
        self.assertIn("expired on 2026-01-01", error.getvalue())


if __name__ == "__main__":
    unittest.main()
