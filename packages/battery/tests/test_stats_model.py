#!/usr/bin/env python3
# SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
# SPDX-License-Identifier: AGPL-3.0-only
"""Host test for the compact battery statistics/model layer.

Compiles tests/test_stats.c against src/battery_stats.c and runs it with a
temporary output directory.  No CAN or vehicle access is needed.
"""
from pathlib import Path
import subprocess
import tempfile

ROOT = Path(__file__).resolve().parents[1]
with tempfile.TemporaryDirectory(prefix="battery-stats-", dir="/tmp/opencode") as directory:
    binary = Path(directory) / "test_stats"
    subprocess.run([
        "gcc", "-O2", "-Wall", "-Wextra", "-Werror",
        "-I", str(ROOT / "src"),
        str(ROOT / "tests" / "test_stats.c"),
        str(ROOT / "src" / "battery_stats.c"),
        "-lm", "-o", str(binary),
    ], check=True)
    subprocess.run([str(binary)], check=True, timeout=60)
