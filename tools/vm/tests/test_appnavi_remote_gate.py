#!/usr/bin/env python3
# SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
# SPDX-License-Identifier: AGPL-3.0-only
"""Run the AppNavi remote fixture suite inside the repository test gate."""

from __future__ import annotations

import subprocess
import sys
import unittest
from pathlib import Path

REPO = Path(__file__).resolve().parents[3]
SUITE = REPO / "tools" / "appnavi-remote"


class AppNaviRemoteGateTests(unittest.TestCase):
    def test_fixture_suite(self) -> None:
        completed = subprocess.run(
            [
                sys.executable,
                "-m",
                "unittest",
                "discover",
                "-s",
                str(SUITE),
                "-p",
                "test_*.py",
                "-v",
            ],
            cwd=REPO,
            capture_output=True,
            text=True,
            timeout=120,
        )
        if completed.returncode != 0:
            self.fail(
                f"AppNavi fixture suite exited {completed.returncode}\n"
                f"stdout:\n{completed.stdout}\n"
                f"stderr:\n{completed.stderr}"
            )


if __name__ == "__main__":
    unittest.main(verbosity=2)
