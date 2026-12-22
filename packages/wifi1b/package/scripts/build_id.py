#!/usr/bin/env python3
# SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
# SPDX-License-Identifier: AGPL-3.0-only
"""Deterministic content identity for the `wifi` package build."""
from __future__ import annotations

import argparse
import hashlib
from pathlib import Path

SKIP_DIRS = {"out", "build", "__pycache__", ".git"}


def digest(package: Path) -> str:
    package = package.resolve()
    repo = package.parents[2]
    legacy = package.parent
    paths = [legacy / "src", legacy / "artifacts/systemd",
             legacy / "artifacts/qml", package / "qml", package / "scripts",
             package / "systemd", package / "migrate", package / "inventory"]
    fixed = [package / "package.json", package / "manifest.template.json",
             package / "files.json", repo / "packages/common/radio_owner.h"]
    sha = hashlib.sha256()
    for path in fixed:
        if path.is_file():
            sha.update(str(path.relative_to(repo)).encode() + b"\0")
            sha.update(path.read_bytes() + b"\0")
    for root in paths:
        if not root.is_dir():
            continue
        for path in sorted(root.rglob("*")):
            if not path.is_file() or any(part in SKIP_DIRS for part in path.parts):
                continue
            sha.update(str(path.relative_to(repo)).encode() + b"\0" +
                       path.read_bytes() + b"\0")
    return sha.hexdigest()


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--package", type=Path,
                        default=Path(__file__).resolve().parents[1])
    parser.add_argument("--short", action="store_true")
    args = parser.parse_args()
    value = digest(args.package)
    print(value[:12] if args.short else value)
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
