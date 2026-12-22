#!/usr/bin/env python3
# SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
# SPDX-License-Identifier: AGPL-3.0-only
"""Regenerate the schema-2 Connect UI manifest from the staged payload.

``scripts/build_payload.sh`` stages the exact QML payload tree under
``out/usb/payload``. This script hashes that tree and reproduces the committed
``manifest.json``. A mismatch is a hard failure; use ``--write`` only after
reviewing the rebuilt payload.
"""
from __future__ import annotations

import argparse
import hashlib
import json
import subprocess
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
PAYLOAD = ROOT / "out/usb/payload"
MANIFEST = ROOT / "manifest.json"

# (payload path, destination, mode) in the order build_payload.sh stages it.
FILES = [
    ("qml/AppHomeScreen/qml_eco3.0/HomeScreen/scourge-packages/connect-ui/ConnectPage.qml",
     "/app/share/AppHomeScreen/qml_eco3.0/HomeScreen/scourge-packages/connect-ui/ConnectPage.qml",
     0o644),
    ("qml/AppHomeScreen/qml_eco3.0/HomeScreen/scourge-packages/connect-ui/Page.qml",
     "/app/share/AppHomeScreen/qml_eco3.0/HomeScreen/scourge-packages/connect-ui/Page.qml",
     0o644),
    ("qml/AppHomeScreen/qml_eco3.0/component/scourge-packages/connect-ui/Tile.qml",
     "/app/share/AppHomeScreen/qml_eco3.0/component/scourge-packages/connect-ui/Tile.qml",
     0o644),
    ("qml/AppHomeScreen/qml_eco3.0/component/scourge-packages/connect-ui/assets/connect_icon_n.png",
     "/app/share/AppHomeScreen/qml_eco3.0/component/scourge-packages/connect-ui/assets/connect_icon_n.png",
     0o644),
]


def digest(path: Path) -> tuple[str, int]:
    data = path.read_bytes()
    return hashlib.sha256(data).hexdigest(), len(data)


def build_manifest() -> dict:
    subprocess.run(["sh", str(ROOT / "scripts/build_payload.sh")], check=True,
                   stdout=subprocess.DEVNULL)
    staged_files = {
        path.relative_to(PAYLOAD).as_posix()
        for path in PAYLOAD.rglob("*") if path.is_file()
    }
    expected = {payload_path for payload_path, _, _ in FILES}
    if staged_files != expected:
        raise SystemExit(
            "build_payload.sh staged an unexpected file set: "
            f"missing={sorted(expected - staged_files)} "
            f"extra={sorted(staged_files - expected)}")
    payload = []
    files = []
    for payload_path, destination, mode in FILES:
        staged = PAYLOAD / payload_path
        if not staged.is_file():
            raise SystemExit(f"build_payload.sh did not stage {staged}")
        sha, size = digest(staged)
        payload.append({"path": payload_path, "sha256": sha, "size": size})
        files.append({
            "payload": payload_path,
            "destination": destination,
            "sha256": sha,
            "size": size,
            "mode": mode,
            "uid": 0,
            "gid": 0,
            "prior": {"kind": "absent"},
        })
    return {
        "schema": 2,
        "id": "connect-ui",
        "version": "0.1.0",
        "class": "app",
        "scope": "package",
        "lineage": "scourge.connect-ui",
        "display_name": "Connect",
        "description": "WIP read-only Connect page shell; no vehicle command bridge.",
        "firmware": ["NE_E.EUR.S5W_L.001.001.260128"],
        "arch": ["x86_64"],
        "manager_min": "0.8.0",
        "protected": False,
        "removable": True,
        "requires_reboot": False,
        "default_install": False,
        "payload": payload,
        "files": files,
        "operations": [],
        "services": [],
        "permissions": {"micom": []},
        "data": [],
        "relations": {
            "provides": [],
            "requires": [],
            "conflicts": [],
            "replaces": [],
        },
        "system_changes": [],
        "adopt": [],
        "ui": {
            "tiles": [{
                "tile_id": "connect",
                "order": 60,
                "display_name": "Connect",
                "tile_qml": "scourge-packages/connect-ui/Tile.qml",
                "page_qml": "scourge-packages/connect-ui/Page.qml",
                "icon": "scourge-packages/connect-ui/assets/connect_icon_n.png",
                "allow_driving": False,
            }],
            "contributions": [],
        },
        "validation": {
            "level": "wip",
            "facets": ["QML offscreen", "manifest conformance"],
        },
    }


def render(document: dict) -> str:
    return json.dumps(document, indent=2) + "\n"


def main() -> int:
    parser = argparse.ArgumentParser()
    parser.add_argument("--write", action="store_true",
                        help="write manifest.json instead of checking it")
    args = parser.parse_args()
    document = build_manifest()
    text = render(document)
    if args.write:
        MANIFEST.write_text(text, encoding="utf-8")
        print(f"wrote {MANIFEST}")
        return 0
    if not MANIFEST.is_file():
        raise SystemExit(f"{MANIFEST} is missing; run with --write after review")
    if MANIFEST.read_text(encoding="utf-8") != text:
        raise SystemExit(
            f"{MANIFEST} is stale; run scripts/build_manifest.py --write "
            "after reviewing the rebuilt payload")
    print("PASS: connect-ui manifest matches the staged payload")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
