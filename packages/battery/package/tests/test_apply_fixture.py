#!/usr/bin/env python3
# SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
# SPDX-License-Identifier: AGPL-3.0-only
"""Disposable plan/apply/remove/rollback fixture for the Battery package.

This uses the real `scourge-pkg` planner/transaction against a temporary
`SCOURGE_FS_ROOT`, a fake systemctl that records service state, and a synthetic
vendor dbus-send matched to a test vendor pin. No car, no real systemd and no
real /rw_data are touched.

Set:
  SCOURGE_PKG_BIN   path to a built scourge-pkg
  SCOURGE_GATES     path to update_gates.json (defaults to config/update_gates.json)
  BATTERY_APPLY_REAL_BUNDLE  optional real-pin bundle to apply/remove/rollback
  BATTERY_VENDOR_SOURCE      vendor dbus-send for BATTERY_APPLY_REAL_BUNDLE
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
BUILDER = PACKAGE / "build_bundle.py"
PKG = os.environ.get("SCOURGE_PKG_BIN")
GATES = Path(os.environ.get("SCOURGE_GATES", REPO / "config/update_gates.json"))


def die(message: str) -> None:
    raise SystemExit(message)


def run(args: list[str], env: dict[str, str], check: bool = True) -> subprocess.CompletedProcess[str]:
    result = subprocess.run(args, env=env, capture_output=True, text=True)
    if check and result.returncode != 0:
        die(f"command failed: {' '.join(args)}\n{result.stdout}\n{result.stderr}")
    return result


def sha256(data: bytes) -> str:
    return hashlib.sha256(data).hexdigest()


def make_vendor(root: Path) -> tuple[Path, Path]:
    vendor = root / "vendor-dbus-send"
    vendor.write_bytes(b"#!/bin/sh\n# synthetic vendor dbus-send for fixture\nexit 0\n")
    vendor.chmod(0o755)
    pin = root / "vendor-pins.json"
    pin.write_text(json.dumps({
        "schema": 1,
        "firmware": "fixture",
        "files": {
            "/usr/bin/dbus-send": {
                "sha256": sha256(vendor.read_bytes()),
                "size": vendor.stat().st_size,
                "mode": 0o755,
            }
        },
    }, indent=2) + "\n")
    return vendor, pin


def make_systemctl(root: Path, fail_enable: bool = False) -> Path:
    state = root / "ctl-state"
    state.mkdir()
    log = root / "ctl.log"
    script = root / "systemctl"
    script.write_text(f"""#!/bin/sh
state={state}
log={log}
unit=
for arg in "$@"; do unit=$arg; done
cmd=$1
echo "$@" >> "$log"
case "$cmd" in
  daemon-reload) exit 0 ;;
  is-enabled) [ -f "$state/enabled.$unit" ] && exit 0 || exit 1 ;;
  is-active) [ -f "$state/active.$unit" ] && exit 0 || exit 1 ;;
  enable) if [ "{1 if fail_enable else 0}" = 1 ]; then exit 1; fi; : > "$state/enabled.$unit"; exit 0 ;;
  disable) rm -f "$state/enabled.$unit"; exit 0 ;;
  restart|start) : > "$state/active.$unit"; exit 0 ;;
  stop) rm -f "$state/active.$unit"; exit 0 ;;
esac
exit 1
""")
    script.chmod(0o755)
    return script


def write_vehicle(root: Path) -> None:
    (root / "vehicle.json").write_text(
        '{"gear":"P","known":true,"age_ms":0}\n')


def build_bundle(root: Path, vendor_pin: Path) -> Path:
    out = root / "bundle"
    result = subprocess.run([
        "python3", str(BUILDER), "--out", str(out), "--no-build", "--unsigned",
        "--vendor-pins", str(vendor_pin), "--force",
    ], capture_output=True, text=True)
    if result.returncode != 0:
        die(result.stdout + result.stderr)
    return out


def env_for(root: Path, systemctl: Path) -> dict[str, str]:
    env = dict(os.environ)
    env.update({
        "SCOURGE_ROOT": str(root / "state"),
        "SCOURGE_FS_ROOT": str(root / "fs"),
        "SCOURGE_GATES": str(GATES),
        "SCOURGE_SYSTEMCTL": str(systemctl),
    })
    env.pop("SCOURGE_NO_SYSTEMD", None)
    env["SCOURGE_PKG_BIN"] = PKG or ""
    return env


def prepare(root: Path, bundle: Path, vendor: Path, fail_enable: bool = False) -> tuple[dict[str, str], Path]:
    fs = root / "fs"
    (fs / "usr/bin").mkdir(parents=True)
    (fs / "etc/systemd/system").mkdir(parents=True)
    (fs / "rw_data/battery").mkdir(parents=True)
    (fs / "rw_data/battery/keep").write_text("owner data\n")
    shutil.copyfile(vendor, fs / "usr/bin/dbus-send")
    (fs / "usr/bin/dbus-send").chmod(0o755)
    (root / "state").mkdir()
    write_vehicle(root / "state")
    systemctl = make_systemctl(root, fail_enable=fail_enable)
    env = env_for(root, systemctl)
    return env, fs


def plan(env: dict[str, str], bundle: Path) -> dict:
    result = run([PKG, "plan", str(bundle), "--allow-unsigned", "--json"], env)
    return json.loads(result.stdout)


def apply(plan_data: dict, env: dict[str, str], bundle: Path) -> subprocess.CompletedProcess[str]:
    args = [PKG, "apply", str(bundle), "--approve", "--allow-unsigned",
            "--consent-fp", plan_data["consent_fp"]]
    for warning in plan_data["warnings"]:
        if warning.get("accept_required"):
            # A coded hard warning is accepted by its stable code; the ID
            # remains the identity for warnings that carry no code.
            args += ["--accept-warning",
                     warning.get("code") or warning["id"]]
    if any(warning.get("h1") for warning in plan_data["warnings"]):
        args.append("--confirm-h1")
    return run(args, env, check=False)


def expect(ok: bool, message: str) -> None:
    if not ok:
        die(message)


def main() -> int:
    if not PKG or not Path(PKG).is_file():
        print("SKIP: set SCOURGE_PKG_BIN to a built scourge-pkg")
        return 0
    if not GATES.is_file():
        print(f"SKIP: gates file missing: {GATES}")
        return 0
    real_bundle = os.environ.get("BATTERY_APPLY_REAL_BUNDLE")
    real_vendor = os.environ.get("BATTERY_VENDOR_SOURCE")
    with tempfile.TemporaryDirectory(prefix="battery-apply-fixture-", dir="/tmp/opencode") as tmp:
        root = Path(tmp)
        if real_bundle:
            if not real_vendor or not Path(real_vendor).is_file():
                die("BATTERY_APPLY_REAL_BUNDLE requires BATTERY_VENDOR_SOURCE")
            bundle = Path(real_bundle).resolve()
            vendor = Path(real_vendor).resolve()
            if not bundle.is_dir():
                die(f"real bundle missing: {bundle}")
        else:
            vendor, pin = make_vendor(root)
            bundle = build_bundle(root, pin)
        env, fs = prepare(root, bundle, vendor)
        p = plan(env, bundle)
        print(f"plan_id={p['plan_id']} consent_fp={p['consent_fp']}")
        expect(p["id"] == "battery", "plan id is not battery")
        applied = apply(p, env, bundle)
        expect(applied.returncode == 0, f"apply failed:\n{applied.stdout}\n{applied.stderr}")
        print(applied.stdout.strip())
        for relative in (
            "app/share/scourge/packages/battery/bin/battery_daemon",
            "app/share/scourge/packages/battery/bin/micom-send",
            "app/share/AppHomeScreen/qml_eco3.0/component/scourge-packages/battery/Tile.qml",
            "app/share/AppHomeScreen/qml_eco3.0/HomeScreen/scourge-packages/battery/Page.qml",
            "etc/systemd/system/battery-daemon.service",
            "app/share/scourge/packages/battery/bin/CANService",
        ):
            expect((fs / relative).is_file(), f"apply did not create {relative}")
        expect((fs / "app/share/scourge/packages/battery/bin/CANService").read_bytes() == vendor.read_bytes(),
               "CANService is not the pinned vendor copy")
        ctl = root / "ctl-state"
        expect((ctl / "enabled.battery-daemon.service").exists(), "unit was not enabled")
        expect((ctl / "active.battery-daemon.service").exists(), "unit was not started")
        expect((fs / "rw_data/battery/keep").read_text() == "owner data\n",
               "owner data changed during apply")

        removed = run([PKG, "remove", "battery", "--approve"], env, check=False)
        expect(removed.returncode == 0, f"remove failed:\n{removed.stdout}\n{removed.stderr}")
        print(removed.stdout.strip())
        for relative in (
            "app/share/scourge/packages/battery/bin/battery_daemon",
            "app/share/scourge/packages/battery/bin/micom-send",
            "app/share/AppHomeScreen/qml_eco3.0/component/scourge-packages/battery/Tile.qml",
            "app/share/AppHomeScreen/qml_eco3.0/HomeScreen/scourge-packages/battery/Page.qml",
            "etc/systemd/system/battery-daemon.service",
            "app/share/scourge/packages/battery/bin/CANService",
        ):
            expect(not (fs / relative).exists(), f"remove left {relative}")
        expect(not (ctl / "enabled.battery-daemon.service").exists(), "unit stayed enabled")
        expect(not (ctl / "active.battery-daemon.service").exists(), "unit stayed active")
        expect((fs / "rw_data/battery/keep").read_text() == "owner data\n",
               "owner data was removed")

        # Rollback fixture: a service-enable failure must undo the file writes.
        rollback_root = root / "rollback"
        rollback_root.mkdir()
        env2, fs2 = prepare(rollback_root, bundle, vendor, fail_enable=True)
        p2 = plan(env2, bundle)
        failed = apply(p2, env2, bundle)
        expect(failed.returncode != 0, "apply unexpectedly succeeded with failing service enable")
        print(f"rollback plan_id={p2['plan_id']} rc={failed.returncode}")
        for relative in (
            "app/share/scourge/packages/battery/bin/battery_daemon",
            "app/share/scourge/packages/battery/bin/micom-send",
            "app/share/AppHomeScreen/qml_eco3.0/component/scourge-packages/battery/Tile.qml",
            "app/share/AppHomeScreen/qml_eco3.0/HomeScreen/scourge-packages/battery/Page.qml",
            "etc/systemd/system/battery-daemon.service",
            "app/share/scourge/packages/battery/bin/CANService",
        ):
            expect(not (fs2 / relative).exists(), f"rollback left {relative}")
    print("PASS: Battery plan/apply/remove/rollback fixture")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
