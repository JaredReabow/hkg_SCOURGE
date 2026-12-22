#!/usr/bin/env python3
# SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
# SPDX-License-Identifier: AGPL-3.0-only
"""Regenerate the schema-2 Reboot manifest from the built payload.

``scripts/build_payload.sh`` stages the exact payload tree
(``bin/``, ``systemd/``, ``qml/AppHomeScreen/qml_eco3.0/...`` and
``assets/reboot/...``). This script hashes that tree and reproduces the
committed ``manifest.json``. A mismatch is a hard failure; use ``--write``
only after reviewing the rebuilt payload.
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
    ("assets/reboot/reboot_icon_d.png",
     "/app/share/AppHomeScreen/qml_eco3.0/component/scourge-packages/reboot/assets/reboot_icon_d.png",
     0o644),
    ("assets/reboot/reboot_icon_n.png",
     "/app/share/AppHomeScreen/qml_eco3.0/component/scourge-packages/reboot/assets/reboot_icon_n.png",
     0o644),
    ("bin/reboot_daemon",
     "/app/share/scourge/packages/reboot/bin/reboot_daemon",
     0o755),
    ("qml/AppHomeScreen/qml_eco3.0/HomeScreen/scourge-packages/reboot/Page.qml",
     "/app/share/AppHomeScreen/qml_eco3.0/HomeScreen/scourge-packages/reboot/Page.qml",
     0o644),
    ("qml/AppHomeScreen/qml_eco3.0/component/scourge-packages/reboot/Tile.qml",
     "/app/share/AppHomeScreen/qml_eco3.0/component/scourge-packages/reboot/Tile.qml",
     0o644),
    ("systemd/reboot-daemon.service",
     "/etc/systemd/system/reboot-daemon.service",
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
        "id": "reboot",
        "version": "0.1.0",
        "class": "app",
        "scope": "package",
        "lineage": "scourge.reboot",
        "display_name": "Reboot",
        "description": "Independent Reboot tile, page and 8092 daemon.",
        "firmware": ["NE_E.EUR.S5W_L.001.001.260128"],
        "arch": ["x86_64"],
        "manager_min": "0.7.0",
        "protected": False,
        "removable": True,
        "requires_reboot": False,
        "default_install": False,
        "payload": payload,
        "files": files,
        "operations": [],
        "services": [{
            "unit": "reboot-daemon.service",
            "enable": True,
            "start": "try",
            "listen": [{
                "protocol": "tcp",
                "address": "127.0.0.1",
                "port": 8092,
                "scope": "loopback",
            }],
        }],
        "permissions": {"micom": []},
        "data": [{"path": "/rw_data/reboot", "purge_on_remove": False}],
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
                "tile_id": "reboot",
                "order": 20,
                "display_name": "Reboot",
                "tile_qml": "scourge-packages/reboot/Tile.qml",
                "page_qml": "scourge-packages/reboot/Page.qml",
                "icon": "scourge-packages/reboot/assets/reboot_icon_n.png",
                "allow_driving": True,
            }],
            "contributions": [],
        },
        "validation": {"level": "offline-only", "facets": ["manager-plan"]},
    }


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--write", action="store_true",
                        help="rewrite the committed manifest after review")
    args = parser.parse_args()

    generated = build_manifest()
    if args.write:
        MANIFEST.write_text(json.dumps(generated, indent=2) + "\n")
        print(f"wrote {MANIFEST}")
        return 0

    if not MANIFEST.is_file():
        raise SystemExit(f"committed manifest missing: {MANIFEST}")
    current = json.loads(MANIFEST.read_text())
    if generated != current:
        print("reboot manifest does not match the built payload")
        for key in sorted(set(generated) | set(current)):
            if generated.get(key) != current.get(key):
                print(f"  {key}: committed differs from regenerated")
        raise SystemExit(1)
    print("manifest is reproducible from the built payload")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
