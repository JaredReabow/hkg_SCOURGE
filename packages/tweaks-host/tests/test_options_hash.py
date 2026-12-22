#!/usr/bin/env python3
# SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
# SPDX-License-Identifier: AGPL-3.0-only
"""Prove the auto-dst options_file pin and receipt-shaped validation."""
from __future__ import annotations

import hashlib
import json
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
sys.path.insert(0, str(ROOT / "common"))
import ui_contributions as contract  # noqa: E402

BASE = ROOT / "tweaks-auto-dst"
DESCRIPTOR = json.loads((BASE / "ui" / "contributions.json").read_text())
CONTROL = next(c for c in DESCRIPTOR["controls"] if c["kind"] == "timezone")
OPTIONS = BASE / "ui" / CONTROL["options_file"]

digest = hashlib.sha256(OPTIONS.read_bytes()).hexdigest()
assert digest == CONTROL["options_sha256"], (digest, CONTROL["options_sha256"])
errors = contract.validate_descriptor(
    DESCRIPTOR,
    expected_host="tweaks",
    package_ports={"tweaks-core": 8091},
    package_files={"tweaks-auto-dst": {CONTROL["options_file"]: digest}},
    service_grants={"tweaks-auto-dst": {"tweaks-core"}},
    timezone_catalog=json.loads(OPTIONS.read_text()),
    installed_packages={"tweaks-auto-dst", "tweaks-core", "tweaks"},
    available_hosts={"tweaks"},
)
assert not errors, errors
print("PASS: auto-dst options_file hash and receipt validation")
