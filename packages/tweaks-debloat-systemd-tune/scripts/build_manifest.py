#!/usr/bin/env python3
# SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
# SPDX-License-Identifier: AGPL-3.0-only
"""Regenerate the schema-2 tweaks-debloat-systemd-tune manifest from the built payload.

``scripts/build_payload.sh`` stages the exact payload tree. This script hashes
that tree, validates the committed ui/contributions.json descriptor, and
reproduces the committed manifest.json. Use --write only after review.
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

# (payload path, destination, mode)
FILES = [
    ('bin/debloat-apply.sh', '/app/share/scourge/packages/tweaks-debloat-systemd-tune/bin/debloat-apply.sh', 493),
    ('config/system-generators-noop.sh', '/app/share/scourge/packages/tweaks-debloat-systemd-tune/config/system-generators-noop.sh', 493),
    ('systemd/dropins/ApplicationLauncher.service.conf', '/app/share/scourge/packages/tweaks-debloat-systemd-tune/systemd/dropins/ApplicationLauncher.service.conf', 420),
    ('systemd/dropins/Dbuslaunch.service.conf', '/app/share/scourge/packages/tweaks-debloat-systemd-tune/systemd/dropins/Dbuslaunch.service.conf', 420),
    ('systemd/dropins/dbus-com.lge.car.micom.service.conf', '/app/share/scourge/packages/tweaks-debloat-systemd-tune/systemd/dropins/dbus-com.lge.car.micom.service.conf', 420),
    ('systemd/dropins/dbus.service.conf', '/app/share/scourge/packages/tweaks-debloat-systemd-tune/systemd/dropins/dbus.service.conf', 420),
    ('systemd/dropins/dlt-system.service.conf', '/app/share/scourge/packages/tweaks-debloat-systemd-tune/systemd/dropins/dlt-system.service.conf', 420),
    ('systemd/dropins/dlt.service.conf', '/app/share/scourge/packages/tweaks-debloat-systemd-tune/systemd/dropins/dlt.service.conf', 420),
    ('systemd/dropins/pas-daemon.service.conf', '/app/share/scourge/packages/tweaks-debloat-systemd-tune/systemd/dropins/pas-daemon.service.conf', 420),
    ('ui/contributions.json', '/rw_data/scourge/packages/tweaks-debloat-systemd-tune/ui/contributions.json', 420),
]

CLASS = "mod"
SCOPE = "system"
DISPLAY_NAME = 'Tweaks Debloat Systemd Tune (BREAKS UI LOAD)'
DESCRIPTION = 'BREAKS UI LOAD — DO NOT USE. WIP priority drop-ins and generator stubs; marked breaks UI load and uninstalled from owner car 2026-12-21.'
LINEAGE = "scourge.tweaks-debloat-systemd-tune"
SERVICES = []
REQUIRES_REBOOT = True
CONTRIBUTIONS = {   'contract': 'ui.contributions@1',
    'schema': 1,
    'host': 'tweaks',
    'host_abi': 'ui.host.tweaks@1',
    'package': 'tweaks-debloat-systemd-tune',
    'type': 'control',
    'controls': [   {   'id': 'debloat.systemd-tune.enabled',
                        'kind': 'toggle',
                        'title': 'Tweak: Debloat - systemd-tune',
                        'description': 'BREAKS UI LOAD - DO NOT USE',
                        'group': 'Debloat',
                        'order': 70,
                        'default': False,
                        'allow_driving': True,
                        'apply': {'kind': 'http', 'service': 'tweaks-core'}}]}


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
    descriptor = json.loads((ROOT / "ui" / "contributions.json").read_text())
    if descriptor != CONTRIBUTIONS:
        raise SystemExit("ui/contributions.json does not match the embedded descriptor")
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
        "id": 'tweaks-debloat-systemd-tune',
        "version": "0.1.4",
        "class": CLASS,
        "scope": SCOPE,
        "lineage": LINEAGE,
        "display_name": DISPLAY_NAME,
        "description": DESCRIPTION,
        "firmware": ["NE_E.EUR.S5W_L.001.001.260128"],
        "arch": ["x86_64"],
        "manager_min": "0.7.0",
        "protected": False,
        "removable": True,
        "requires_reboot": REQUIRES_REBOOT,
        "default_install": False,
        "payload": payload,
        "files": files,
        "operations": [],
        "services": SERVICES,
        "permissions": {"micom": []},
        "data": [{"path": "/rw_data/scourge/packages/tweaks-debloat-systemd-tune",
                    "purge_on_remove": False}],
        "relations": {
            "provides": [],
            "requires": [
                {"name": "ui.host.tweaks", "version": 1},
                {"name": "tweaks.core", "version": 1},
            ],
            "conflicts": [],
            "replaces": [],
        },
        "system_changes": [],
        "adopt": [],
        "ui": {"tiles": [], "contributions": [CONTRIBUTIONS]},
        "validation": {
            "level": "wip",
            "facets": [
                {"name": "manifest, helper exact-restore and Tweaks core/manager host tests",
                 "level": "offline-validated"},
                {"name": "Mode V vendor-systemd-225 lab fixture tweaks-debloat-plugins",
                 "level": "vm-validated",
                 "note": "BREAKS UI LOAD — DO NOT USE; marked by owner and uninstalled from owner car 2026-12-21; potentially unstable and partly tested WIP; host/VM evidence only, not car-validated; full seven-plugin clean boot pending"},
            ],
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
        print("tweaks-debloat-systemd-tune manifest does not match the built payload")
        for key in sorted(set(generated) | set(current)):
            if generated.get(key) != current.get(key):
                print(f"  {key}: committed differs from regenerated")
        raise SystemExit(1)
    print("manifest is reproducible from the built payload")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
