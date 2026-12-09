#!/usr/bin/env python3
# SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
# SPDX-License-Identifier: AGPL-3.0-only
"""Disposable legacy adoption fixture for the Battery package.

Uses the real `scourge-pkg adopt`/remove path, the exact released legacy
daemon (set BATTERY_LEGACY_DAEMON), a fake systemctl and a temporary FS/state
root. The legacy QML/unit outside /rw_data are not adopted by the manager's
single-root inventory model; their exact hashes remain in legacy_priors.json.

Set:
  SCOURGE_PKG_BIN       built scourge-pkg
  BATTERY_LEGACY_DAEMON exact legacy battery_daemon binary (b16a...)
  BATTERY_VENDOR_SOURCE optional vendor dbus-send for a realistic CANService
"""

from __future__ import annotations

import hashlib
import json
import os
import shutil
import subprocess
import tempfile
from pathlib import Path

PACKAGE = Path(__file__).resolve().parents[1]
BATTERY = PACKAGE.parent
REPO = BATTERY.parent.parent
PKG = os.environ.get("SCOURGE_PKG_BIN")
LEGACY = os.environ.get("BATTERY_LEGACY_DAEMON")
VENDOR = os.environ.get("BATTERY_VENDOR_SOURCE")
GATES = Path(os.environ.get("SCOURGE_GATES", REPO / "config/update_gates.json"))


def die(message: str) -> None:
    raise SystemExit(message)


def sha256(path: Path) -> str:
    return hashlib.sha256(path.read_bytes()).hexdigest()


def run(args: list[str], env: dict[str, str], check: bool = True) -> subprocess.CompletedProcess[str]:
    result = subprocess.run(args, env=env, capture_output=True, text=True)
    if check and result.returncode != 0:
        die(f"command failed: {' '.join(args)}\n{result.stdout}\n{result.stderr}")
    return result


def systemctl(root: Path) -> Path:
    state = root / "ctl-state"
    state.mkdir()
    (state / "active.battery-daemon.service").write_text("1")
    script = root / "systemctl"
    script.write_text(f"""#!/bin/sh
state={state}
log={root}/ctl.log
unit=
for arg in "$@"; do unit=$arg; done
cmd=$1
echo "$@" >> "$log"
case "$cmd" in
  daemon-reload) exit 0 ;;
  is-enabled) [ -f "$state/enabled.$unit" ] && exit 0 || exit 1 ;;
  is-active) [ -f "$state/active.$unit" ] && exit 0 || exit 1 ;;
  enable) : > "$state/enabled.$unit"; exit 0 ;;
  disable) rm -f "$state/enabled.$unit"; exit 0 ;;
  restart|start) : > "$state/active.$unit"; exit 0 ;;
  stop) rm -f "$state/active.$unit"; exit 0 ;;
esac
exit 1
""")
    script.chmod(0o755)
    return script


def main() -> int:
    if not PKG or not Path(PKG).is_file():
        print("SKIP: set SCOURGE_PKG_BIN to a built scourge-pkg")
        return 0
    if not LEGACY or not Path(LEGACY).is_file():
        print("SKIP: set BATTERY_LEGACY_DAEMON to the exact released legacy battery_daemon")
        return 0
    if not GATES.is_file():
        print(f"SKIP: gates file missing: {GATES}")
        return 0
    with tempfile.TemporaryDirectory(prefix="battery-adopt-fixture-", dir="/tmp/opencode") as tmp:
        root = Path(tmp)
        fs = root / "fs"
        state = root / "state"
        (fs / "rw_data/battery/bin").mkdir(parents=True)
        state.mkdir()
        (state / "vehicle.json").write_text('{"gear":"P","known":true,"age_ms":0}\n')
        shutil.copyfile(LEGACY, fs / "rw_data/battery/battery_daemon")
        (fs / "rw_data/battery/battery_daemon").chmod(0o755)
        if VENDOR and Path(VENDOR).is_file():
            shutil.copyfile(VENDOR, fs / "rw_data/battery/bin/CANService")
        (fs / "rw_data/battery/bin/micom-send").write_text("#!/bin/sh\nexit 0\n")
        (fs / "rw_data/battery/status.json").write_text("{}\n")
        (fs / "rw_data/battery/keep").write_text("owner data\n")
        catalog = json.loads((PACKAGE / "legacy_catalog.example.json").read_text())
        # The schema-2 example catalog declares one complete captured set
        # (`s2-b16a`) pinned to the released daemon; there is no any_of.
        (state / "legacy_catalog.json").write_text(json.dumps(catalog, indent=2) + "\n")
        systemctl_path = systemctl(root)
        env = dict(os.environ)
        env.update({
            "SCOURGE_ROOT": str(state),
            "SCOURGE_FS_ROOT": str(fs),
            "SCOURGE_GATES": str(GATES),
            "SCOURGE_SYSTEMCTL": str(systemctl_path),
        })
        env.pop("SCOURGE_NO_SYSTEMD", None)

        dry = run([PKG, "adopt", "battery.legacy", "--json"], env)
        dry_data = json.loads(dry.stdout)
        if dry_data["status"] != "verified" or not dry_data["service_active"]:
            die(f"unexpected dry-run: {dry_data}")
        if dry_data.get("set_id") != "s2-b16a" or not dry_data.get("verified"):
            die(f"unexpected dry-run set match: {dry_data}")
        if dry_data.get("snapshot_bytes", 0) <= 0 or dry_data.get("snapshot_inodes", 0) <= 0:
            die(f"dry-run did not report the snapshot need: {dry_data}")
        print(f"legacy_daemon_sha256={sha256(fs / 'rw_data/battery/battery_daemon')}")
        approved = run([PKG, "adopt", "battery.legacy", "--approve", "--json"], env)
        adopted = json.loads(approved.stdout)
        if adopted["status"] != "adopted" or not adopted["service_stopped"]:
            die(f"unexpected adoption: {adopted}")
        if (root / "ctl-state" / "active.battery-daemon.service").exists():
            die("legacy service was not stopped")
        snapshot = Path(adopted["snapshot"])
        if not snapshot.is_dir():
            die(f"missing adoption snapshot: {snapshot}")
        listed = run([PKG, "status", "battery", "--json"], env)
        receipt = json.loads(listed.stdout)["installed"]
        if receipt.get("provenance") != "legacy-adopted":
            die(f"unexpected receipt: {receipt}")
        if receipt.get("legacy_service_enabled") is not False:
            die(f"prior enablement was not captured: {receipt}")
        if receipt.get("legacy_service_active") is not True:
            die(f"prior active state was not captured: {receipt}")
        print(f"adopted={adopted['legacy_id']} snapshot={snapshot}")

        removed = run([PKG, "remove", "battery", "--approve"], env, check=False)
        if removed.returncode != 0:
            die(f"remove failed:\n{removed.stdout}\n{removed.stderr}")
        if not (root / "ctl-state" / "active.battery-daemon.service").exists():
            die("legacy service was not restored")
        if (fs / "rw_data/battery/keep").read_text() != "owner data\n":
            die("owner data changed during adoption removal")
        if not (fs / "rw_data/battery/battery_daemon").is_file():
            die("adopted runtime bytes disappeared after receipt removal")
    print("PASS: Battery legacy adoption/remove fixture")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
