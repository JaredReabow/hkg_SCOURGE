#!/usr/bin/env python3
# SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
# SPDX-License-Identifier: AGPL-3.0-only
"""Fail if a built `wifi` runtime carries an unexpected Wifi1b identity.

Legacy references are allowed only in the migration/cleanup module, its
inventory and the package README. The daemon, unit, drop-ins, adapter QML,
sample config and ports metadata must be pure `wifi`.
"""
from __future__ import annotations

import argparse
import sys
from pathlib import Path

LEGACY = ("wifi1b", "Wifi1b", "WIFI1B")
ALLOWED_PREFIXES = ("migrate/", "inventory/", "catalog/")
ALLOWED_FILES = {"README.txt"}


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("payload", type=Path)
    args = parser.parse_args()
    payload = args.payload.resolve()
    if not payload.is_dir():
        raise SystemExit(f"payload directory missing: {payload}")
    findings: list[str] = []
    for path in sorted(payload.rglob("*")):
        if not path.is_file():
            continue
        rel = path.relative_to(payload).as_posix()
        allowed = rel in ALLOWED_FILES or rel.startswith(ALLOWED_PREFIXES)
        data = path.read_bytes()
        if b"wifi1b" not in data and b"Wifi1b" not in data and b"WIFI1B" not in data:
            continue
        if allowed:
            continue
        findings.append(rel)
    if findings:
        print("FAIL: unexpected Wifi1b identity in built runtime:", file=sys.stderr)
        for rel in findings:
            print(f"  {rel}", file=sys.stderr)
        return 1
    print("PASS: built runtime has no unexpected Wifi1b identity")
    return 0


if __name__ == "__main__":
    sys.exit(main())
