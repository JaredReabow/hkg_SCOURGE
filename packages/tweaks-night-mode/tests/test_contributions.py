#!/usr/bin/env python3
# SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
# SPDX-License-Identifier: AGPL-3.0-only
"""Validate the TS4 per-tweak contribution descriptors."""
from __future__ import annotations

import json
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
sys.path.insert(0, str(ROOT / "common"))
import ui_contributions as contract  # noqa: E402

PACKAGES = [
    "tweaks-night-mode",
    "tweaks-deep-red",
    "tweaks-disclaimer",
    "tweaks-auto-dst",
    "tweaks-ota-block",
    "tweaks-dlt",
]


def main() -> int:
    errors: list[str] = []
    for package in PACKAGES:
        base = ROOT / package
        doc = json.loads((base / "ui" / "contributions.json").read_text())
        manifest = json.loads((base / "manifest.json").read_text())
        if manifest.get("id") != package:
            errors.append(f"{package}: manifest id is {manifest.get('id')!r}")
        if manifest.get("schema") != 2:
            errors.append(f"{package}: manifest is not schema 2")
        if manifest.get("ui", {}).get("contributions") != [doc]:
            errors.append(f"{package}: descriptor is not embedded in the manifest")
        dests = {f.get("destination") for f in manifest.get("files", [])}
        expected = f"/rw_data/scourge/packages/{package}/ui/contributions.json"
        if expected not in dests:
            errors.append(f"{package}: manifest does not install {expected}")
        data = manifest.get("data", [])
        if data != [{"path": f"/rw_data/scourge/packages/{package}",
                     "purge_on_remove": False}]:
            errors.append(f"{package}: manifest data path is not package-owned")
        zones = None
        zones_path = base / "ui" / "zones.json"
        if zones_path.exists():
            zones = json.loads(zones_path.read_text())
        files = {}
        for path in (base / "ui").glob("*.json"):
            if path.name == "contributions.json":
                continue
            import hashlib
            digest = hashlib.sha256(path.read_bytes()).hexdigest()
            files[path.name] = digest
            files[f"scourge-packages/{package}/{path.name}"] = digest
        for error in contract.validate_descriptor(
            doc,
            expected_host="tweaks",
            package_ports={"tweaks-core": 8091},
            package_files={package: files},
            service_grants={package: {"tweaks-core"}},
            timezone_catalog=zones,
            installed_packages={package, "tweaks-core", "tweaks"},
            available_hosts={"tweaks"},
        ):
            errors.append(f"{package}: {error}")
    if errors:
        print("\n".join(errors), file=sys.stderr)
        return 1
    print(f"PASS: {len(PACKAGES)} TS4 contribution descriptors")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
