#!/usr/bin/env python3
# SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
# SPDX-License-Identifier: AGPL-3.0-only
"""Regenerate or verify the schema-2 netbridge manifest from its payload."""
from __future__ import annotations

import argparse
import hashlib
import json
import subprocess
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
PAYLOAD = ROOT / "out/usb/payload"
MANIFEST = ROOT / "manifest.json"

FILES = [
    ("bin/netbridge_daemon",
     "/app/share/scourge/packages/netbridge/bin/netbridge_daemon", 0o755),
    ("systemd/netbridge-daemon.service",
     "/etc/systemd/system/netbridge-daemon.service", 0o644),
    ("qml/AppHomeScreen/qml_eco3.0/HomeScreen/scourge-packages/netbridge/Page.qml",
     "/app/share/AppHomeScreen/qml_eco3.0/HomeScreen/scourge-packages/netbridge/Page.qml", 0o644),
]


def digest(path: Path) -> tuple[str, int]:
    data = path.read_bytes()
    return hashlib.sha256(data).hexdigest(), len(data)


def build_manifest() -> dict:
    subprocess.run(["sh", str(ROOT / "scripts/build_payload.sh")], check=True,
                   stdout=subprocess.DEVNULL)
    staged = {p.relative_to(PAYLOAD).as_posix()
              for p in PAYLOAD.rglob("*") if p.is_file()}
    expected = {payload_path for payload_path, _, _ in FILES}
    if staged != expected:
        raise SystemExit(
            "build_payload.sh staged an unexpected file set: "
            f"missing={sorted(expected - staged)} extra={sorted(staged - expected)}")
    payload = []
    files = []
    for payload_path, destination, mode in FILES:
        staged_path = PAYLOAD / payload_path
        if not staged_path.is_file():
            raise SystemExit(f"build_payload.sh did not stage {staged_path}")
        sha, size = digest(staged_path)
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
        "id": "netbridge",
        "version": "0.1.4",
        "class": "app",
        "scope": "package",
        "lineage": "scourge.netbridge",
        "display_name": "Pi Netbridge",
        "description": "Manage and monitor Pi Netbridge routing, DNS and USB link.",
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
        "services": [{
            "unit": "netbridge-daemon.service",
            "enable": True,
            "start": "try",
            "listen": [{
                "protocol": "tcp",
                "address": "127.0.0.1",
                "port": 8097,
                "scope": "loopback",
            }],
        }],
        "permissions": {"micom": []},
        "data": [{"path": "/rw_data/netbridge", "purge_on_remove": False}],
        "relations": {
            "provides": [],
            "requires": [{"name": "ui.host.network", "version": 1}],
            "conflicts": [],
            "replaces": [],
        },
        "system_changes": [{"kind": "home-ui-refresh"}],
        "adopt": [],
        "ui": {
            "tiles": [],
            "contributions": [],
        },
        "validation": {
            "level": "offline-only",
            "facets": ["daemon HTTP/control tests", "adapter QML", "manager plan"],
        },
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
        print("netbridge manifest does not match the built payload")
        for key in sorted(set(generated) | set(current)):
            if generated.get(key) != current.get(key):
                print(f"  {key}: committed differs from regenerated")
        raise SystemExit(1)
    print("netbridge manifest is reproducible from the built payload")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
