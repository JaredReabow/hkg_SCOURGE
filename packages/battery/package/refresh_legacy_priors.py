#!/usr/bin/env python3
# SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
# SPDX-License-Identifier: AGPL-3.0-only
"""Append current first-party artifact hashes to the legacy Battery priors.

Run this after the Battery App branch changes a tracked legacy artifact. It
never removes an old variant; an unknown legacy install must still stop
adoption. The `battery_daemon` source build is not a released installer pin;
pass --include-daemon only for a local build-local test entry and keep it
marked provisional.
"""

from __future__ import annotations

import argparse
import hashlib
import json
from pathlib import Path
from typing import Any

PACKAGE = Path(__file__).resolve().parent
BATTERY = PACKAGE.parent
COMPONENTS = {
    "BatteryPage.qml": ["artifacts/qml/AppHomeScreen/qml_eco3.0/HomeScreen/BatteryPage.qml"],
    "BatteryTile.qml": ["artifacts/qml/AppHomeScreen/qml_eco3.0/component/BatteryTile.qml"],
    "BatterySwitch.qml": ["artifacts/qml/AppHomeScreen/qml_eco3.0/component/BatterySwitch.qml"],
    "Advanced.qml": [
        "artifacts/qml/AppHomeScreen/qml_eco3.0/HomeScreen/QHMI_HomeScreenMain_Advanced.qml",
        "artifacts/qml/AppHomeScreen/qml_eco3.0/HomeScreen/QHMI_HomeScreenMain_Advanced.hello.qml",
        "artifacts/qml/AppHomeScreen/qml_eco3.0/HomeScreen/QHMI_HomeScreenMain_Advanced.wifi.qml",
        "artifacts/qml/AppHomeScreen/qml_eco3.0/HomeScreen/QHMI_HomeScreenMain_Advanced.hello_wifi.qml",
    ],
    "battery_icon_n.png": ["artifacts/assets/battery/battery_icon_n.png"],
    "battery_icon_d.png": ["artifacts/assets/battery/battery_icon_d.png"],
    "battery-daemon.service": ["artifacts/systemd/battery-daemon.service"],
}


def sha256(path: Path) -> str:
    digest = hashlib.sha256()
    with path.open("rb") as handle:
        for chunk in iter(lambda: handle.read(1024 * 1024), b""):
            digest.update(chunk)
    return digest.hexdigest()


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--battery-root", type=Path, default=BATTERY)
    parser.add_argument("--priors", type=Path, default=PACKAGE / "legacy_priors.json")
    parser.add_argument("--include-daemon", action="store_true",
                        help="add the in-tree daemon build as a provisional variant")
    args = parser.parse_args()
    root = args.battery_root.resolve()
    priors = json.loads(args.priors.read_text())
    files = priors.setdefault("files", {})
    added = 0
    for component, relatives in COMPONENTS.items():
        entries = files.setdefault(component, [])
        known = {entry.get("sha256") for entry in entries if isinstance(entry, dict)}
        for relative in relatives:
            path = root / relative
            if not path.is_file():
                continue
            digest = sha256(path)
            if digest in known:
                continue
            entries.append({"sha256": digest, "size": path.stat().st_size})
            known.add(digest)
            added += 1
    if args.include_daemon:
        daemon = root / "src/battery_daemon"
        if daemon.is_file():
            entries = files.setdefault("battery_daemon", [])
            known = {entry.get("sha256") for entry in entries if isinstance(entry, dict)}
            digest = sha256(daemon)
            if digest not in known:
                entries.append({
                    "sha256": digest,
                    "size": daemon.stat().st_size,
                    "provisional": True,
                    "source": "in-tree static build; not a released legacy installer pin",
                })
                added += 1
    args.priors.write_text(json.dumps(priors, indent=2) + "\n")
    print(f"legacy priors: {args.priors} ({added} new variant(s))")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
