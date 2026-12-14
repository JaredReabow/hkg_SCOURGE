#!/usr/bin/env python3
# SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
# SPDX-License-Identifier: AGPL-3.0-only

"""Run the scourge-shot package tests inside the repository test gate."""

from __future__ import annotations

import subprocess
import sys
import unittest
from pathlib import Path

VM = Path(__file__).resolve().parents[1]
PACKAGE = VM.parents[1] / "packages" / "scourge-shot"


class ScourgeShotTests(unittest.TestCase):
    def run_check(self, *command: str) -> None:
        completed = subprocess.run(
            list(command),
            cwd=PACKAGE,
            capture_output=True,
            text=True,
            timeout=120,
        )
        if completed.returncode != 0:
            self.fail(
                f"{' '.join(command)} exited {completed.returncode}\n"
                f"stdout:\n{completed.stdout}\n"
                f"stderr:\n{completed.stderr}"
            )

    def test_syntax(self) -> None:
        self.run_check("bash", "-n", "payload/bin/scourge-shot")
        self.run_check("bash", "-n", "tests/test_cli.sh")
        for script in (
            "host/scourge-shot-put",
            "scripts/verify_bundle.py",
            "tests/test_manifest.py",
            "tests/test_shot_put.py",
        ):
            source = (PACKAGE / script).read_text()
            compile(source, str(PACKAGE / script), "exec")

    def test_bundle_gate(self) -> None:
        self.run_check(sys.executable, "scripts/verify_bundle.py")

    def test_cli(self) -> None:
        self.run_check("bash", "tests/test_cli.sh")

    def test_manifest(self) -> None:
        self.run_check(sys.executable, "tests/test_manifest.py")

    def test_desktop_client(self) -> None:
        self.run_check(sys.executable, "tests/test_shot_put.py")


if __name__ == "__main__":
    unittest.main(verbosity=2)
