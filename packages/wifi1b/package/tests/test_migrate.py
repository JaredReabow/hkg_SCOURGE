#!/usr/bin/env python3
# SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
# SPDX-License-Identifier: AGPL-3.0-only
"""Fake-root migration tests for the legacy Wifi1b -> wifi driver."""
from __future__ import annotations

import hashlib
import json
import os
import shutil
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

PKG = Path(__file__).resolve().parents[1]
LEGACY = PKG.parent
LEGACY_QML = LEGACY / "artifacts/qml/AppHomeScreen/qml_eco3.0"
LEGACY_SYSTEMD = LEGACY / "artifacts/systemd"
SHARED = [
    "HomeScreen/QHMI_HomeScreenMain_Advanced.qml",
    "HomeScreen/QHMI_HomeScreenMain_Wide.qml",
    "HomeScreen/Screen_HomeScreen_AllMenus.qml",
    "HomeScreen/Screen_HomeScreen_Submenu_Setup.qml",
    "component/QCustomizedMenuListAllowEmpty.qml",
]
LEGACY_QML_FILES = [
    "HomeScreen/Wifi1bPage.qml",
    "component/Wifi1bTile.qml",
    "component/Wifi1bSwitch.qml",
    "component/Wifi1bButton.qml",
]
ACCOUNT_LINES = {
    "passwd": "wifi1b:x:0:0:WiFi2:/rw_data/wifi1b/home:/bin/sh",
    "passwd.legacy": "wifi1b:x:0:0:WiFi2:/rw_data/wifi1b/home:/bin/sh",
    "passwd.secure": "wifi1b:x:0:0:WiFi2:/rw_data/wifi1b/home:/bin/sh",
    "shadow": "wifi1b:!:19000:0:99999:7:::",
    "shadow.Global": "wifi1b:!:19000:0:99999:7:::",
}
SYSTEMCTL = """#!/bin/sh
state="${FAKE_STATE:?}"
printf '%s\\n' "$*" >> "$state/log"
cmd=$1; shift
quiet=0
unit=""
for arg in "$@"; do
    case "$arg" in
        --quiet) quiet=1 ;;
        -*) ;;
        *) unit=$arg ;;
    esac
done
read_value() { cat "$state/$1" 2>/dev/null || echo 0; }
case "$cmd" in
    is-active)
        value=0
        case "$unit" in
            wifi1b-daemon.service) value=$(read_value active.wifi1b) ;;
            wifi-daemon.service) value=$(read_value active.wifi) ;;
        esac
        if [ "$value" = 1 ]; then [ "$quiet" = 1 ] || echo active; exit 0; fi
        [ "$quiet" = 1 ] || echo inactive; exit 3 ;;
    is-enabled)
        value=0
        case "$unit" in
            wifi1b-daemon.service) value=$(read_value enabled.wifi1b) ;;
            wifi-daemon.service) value=$(read_value enabled.wifi) ;;
        esac
        if [ "$value" = 1 ]; then [ "$quiet" = 1 ] || echo enabled; exit 0; fi
        [ "$quiet" = 1 ] || echo disabled; exit 1 ;;
    stop)
        case "$unit" in wifi1b-daemon.service) echo 0 > "$state/active.wifi1b" ;; wifi-daemon.service) echo 0 > "$state/active.wifi" ;; esac ;;
    start)
        case "$unit" in wifi1b-daemon.service) echo 1 > "$state/active.wifi1b" ;; wifi-daemon.service) echo 1 > "$state/active.wifi" ;; esac ;;
    enable)
        case "$unit" in wifi1b-daemon.service) echo 1 > "$state/enabled.wifi1b" ;; wifi-daemon.service) echo 1 > "$state/enabled.wifi" ;; esac ;;
    disable)
        case "$unit" in wifi1b-daemon.service) echo 0 > "$state/enabled.wifi1b" ;; wifi-daemon.service) echo 0 > "$state/enabled.wifi" ;; esac ;;
    daemon-reload) : ;;
esac
exit 0
"""


def sha256(path: Path) -> str:
    return hashlib.sha256(path.read_bytes()).hexdigest()


def write(path: Path, text: str, mode: int = 0o644) -> Path:
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text(text, encoding="utf-8")
    path.chmod(mode)
    return path


def build_fixture(tmp: Path) -> Path:
    root = tmp / "root"
    root.mkdir()
    state = tmp / "state"
    state.mkdir()
    for name, value in (("active.wifi1b", "1"), ("enabled.wifi1b", "1"),
                        ("active.wifi", "0"), ("enabled.wifi", "0")):
        write(state / name, value + "\n")
    write(root / "bin/systemctl", SYSTEMCTL, 0o755)
    (root / "bin/systemctl").chmod(0o755)

    daemon = root / "rw_data/wifi1b/wifi1b_daemon"
    write(daemon, "#!/bin/sh\n"
                  "if [ -e '%s' ]; then echo '{\"mode\":\"client\",\"wlan_on\":true}'; "
                  "else echo '{\"mode\":\"off\",\"wlan_on\":false}'; fi\n" %
          (root / "radio_on"), 0o755)
    write(root / "rw_data/wifi1b/bin/wifi1b_qmlpatch", "legacy patcher\n", 0o755)
    write(root / "rw_data/wifi1b/bin/dropbearmulti", "legacy dropbear\n", 0o755)
    write(root / "rw_data/wifi1b/config.conf", "ssid=OwnerNetwork\n", 0o600)
    write(root / "rw_data/wifi1b/ssh/authorized_keys", "ssh-ed25519 test\n", 0o600)
    (root / "rw_data/wifi1b/home").mkdir(parents=True, exist_ok=True)
    for name, line in ACCOUNT_LINES.items():
        prefix = "root:x:0:0:root:/root:/bin/sh\n" if name == "passwd" else ""
        write(root / "etc" / name, prefix + line + "\n",
              0o600 if name.startswith("shadow") else 0o644)
    shutil.copyfile(LEGACY_SYSTEMD / "wifi1b-daemon.service",
                    write(root / "etc/systemd/system/wifi1b-daemon.service", ""))
    shutil.copyfile(LEGACY_SYSTEMD / "60-wifi1b-foreground.conf",
                    write(root / "etc/systemd/system/carplay_mdnsd.service.d/"
                                "60-wifi1b-foreground.conf", ""))
    shutil.copyfile(LEGACY_SYSTEMD / "60-connman-nodevice.conf",
                    write(root / "etc/systemd/system/connman.service.d/"
                                "60-scourge-nodevice.conf", ""))
    shutil.copyfile(LEGACY_SYSTEMD / "wifi1b-daemon.service",
                    root / "etc/systemd/system/wifi1b-daemon.service")
    for rel in LEGACY_QML_FILES:
        dest = root / "app/share/AppHomeScreen/qml_eco3.0" / rel
        dest.parent.mkdir(parents=True, exist_ok=True)
        shutil.copyfile(LEGACY_QML / rel, dest)
    write(root / "app/share/AppHomeScreen/wifi1b/wifi1b_icon_n.png", "png\n")
    write(root / "app/share/AppHomeScreen/wifi1b/wifi1b_icon_d.png", "png\n")

    ledger_lines = []
    for index, rel in enumerate(SHARED):
        write(root / "app/share/AppHomeScreen/qml_eco3.0" / rel,
              "// WIFI1B_PAYLOAD_260128\nItem {}\n")
        write(root / ("rw_data/wifi1b/backup/latest/transaction/item%d" % index),
              "// base %s\nItem {}\n" % rel)
        ledger_lines.append("item%d|1|%s" %
                            (index, root / "app/share/AppHomeScreen/qml_eco3.0" / rel))
    write(root / "rw_data/wifi1b/backup/latest/transaction/files",
          "\n".join(ledger_lines) + "\n")
    return root


DUAL_STAMP = "20260301T090000Z"
OLD_WIFI_ARCHIVE = {
    "wifi_daemon": ("#!/bin/sh\necho old-wifi\n", 0o755),
    "config.conf": ("ssid=OldNetwork\n", 0o600),
    "ssh/authorized_keys": ("ssh-rsa AAAAB3old-owner-key\n", 0o600),
    "backup/latest/transaction/files": ("item0|1|custom\n", 0o600),
}


def build_dual_fixture(tmp: Path) -> Path:
    """The dual case: old WiFi removed and archived, Wifi1b adopted.

    Mirrors the legacy flow (packages/migrate): `/rw_data/wifi` is archived to
    the owner's stick and the current shared QML preserved there, the
    `wifi-daemon.service` unit, `WifiPage.qml` and `WifiTile.qml` are gone, and
    the product `car` account stays. The Wifi1b install is adopted with a
    `legacy-adopted` receipt, an adoption snapshot, the rebased restore point
    and its QML transaction ledger.
    """
    root = build_fixture(tmp)
    # The legacy flow rebases the Wifi1b restore point and repoints `latest`.
    backup = root / "rw_data/wifi1b/backup"
    rebased = backup / (DUAL_STAMP + "-migrate")
    (backup / "latest").rename(rebased)
    (backup / "latest").symlink_to(rebased)
    write(root / "etc/passwd", "root:x:0:0:root:/root:/bin/sh\n"
                              "car:x:0:0:SCOURGE:/home/car:/bin/sh\n"
                              + ACCOUNT_LINES["passwd"] + "\n", 0o644)
    write(root / "etc/passwd.legacy", "car:x:0:0:SCOURGE:/home/car:/bin/sh\n"
                                      + ACCOUNT_LINES["passwd.legacy"] + "\n", 0o644)
    write(root / "etc/shadow", "car:!:19000:0:99999:7:::\n"
                               + ACCOUNT_LINES["shadow"] + "\n", 0o600)
    # Manager-side adoption record (docs/25 §2.7, §4): receipt + snapshot.
    state = root / "rw_data/scourge/state"
    write(state / "installed/wifi1b.json", json.dumps({
        "schema": 2,
        "id": "wifi1b",
        "version": "1.7.2",
        "class": "app",
        "scope": "system",
        "provenance": "legacy-adopted",
        "legacy_id": "wifi1b",
        "lineage": "scourge.wifi1b",
        "protected": False,
        "removable": True,
        "adoption_backup": "/rw_data/scourge/backups/wifi1b",
        "legacy_service": "wifi1b-daemon.service",
        "legacy_service_active": True,
        "legacy_service_enabled": True,
        "services": ["wifi1b-daemon.service"],
        "data": ["/rw_data/wifi1b"],
    }, indent=2, sort_keys=True) + "\n")
    write(state / "receipts/last.json", json.dumps({
        "schema": 2, "id": "wifi1b", "transaction": DUAL_STAMP,
        "provenance": "legacy-adopted",
    }, indent=2, sort_keys=True) + "\n")
    snapshot = root / "rw_data/scourge/backups/wifi1b"
    snapshot.mkdir(parents=True)
    shutil.copyfile(root / "etc/systemd/system/wifi1b-daemon.service",
                    snapshot / "unit")
    (snapshot / "unit").chmod(0o644)
    shutil.copyfile(root / "rw_data/wifi1b/config.conf", snapshot / "config")
    (snapshot / "config").chmod(0o600)
    # One-way old-WiFi archive and QML snapshot on the stick.
    archive = tmp / "stick/backup" / ("wifi-pre-migration-" + DUAL_STAMP + ".dir") / "wifi"
    for rel, (text, mode) in OLD_WIFI_ARCHIVE.items():
        write(archive / rel, text, mode)
    write(tmp / "stick/backup" / ("wifi-removal-qml-" + DUAL_STAMP)
          / "HomeScreen/QHMI_HomeScreenMain_Advanced.qml",
          "// pre-wifi1b base\nItem {}\n", 0o600)
    return root


def file_state(path: Path) -> tuple[str, int]:
    return (sha256(path), path.stat().st_mode & 0o777)


def tree_state(root: Path) -> dict[str, tuple[str, int]]:
    """Hash and mode of every entry, so "exactly as before" is asserted."""
    state: dict[str, tuple[str, int]] = {}
    for path in sorted(root.rglob("*")):
        rel = str(path.relative_to(root))
        mode = path.lstat().st_mode & 0o777
        if path.is_symlink():
            state[rel] = ("link:" + os.readlink(path), mode)
        elif path.is_file():
            state[rel] = (sha256(path), mode)
        else:
            state[rel] = ("dir", mode)
    return state


def service_state(tmp: Path) -> dict[str, str]:
    return {name: (tmp / "state" / name).read_text(encoding="utf-8").strip()
            for name in ("active.wifi1b", "enabled.wifi1b",
                         "active.wifi", "enabled.wifi")}


def build_payload(tmp: Path, root: Path) -> Path:
    payload = tmp / "payload"
    qml = payload / "qml"
    (qml / "assets").mkdir(parents=True)
    src = PKG / "qml/AppHomeScreen/qml_eco3.0"
    shutil.copyfile(src / "HomeScreen/scourge-packages/wifi/Page.qml", qml / "Page.qml")
    for name in ("Tile.qml", "WifiSwitch.qml", "WifiButton.qml"):
        shutil.copyfile(src / "component/scourge-packages/wifi" / name, qml / name)
    for name in ("wifi_icon_n.png", "wifi_icon_d.png"):
        shutil.copyfile(src / "component/scourge-packages/wifi/assets" / name,
                        qml / "assets" / name)
    (payload / "systemd").mkdir()
    unit = (PKG / "systemd/wifi-daemon.service.in").read_text(encoding="utf-8")
    write(payload / "systemd/wifi-daemon.service", unit.replace("@HTTP_PORT@", "8093"))
    for name in ("60-wifi-foreground.conf", "60-connman-nodevice.conf"):
        shutil.copyfile(PKG / "systemd" / name, payload / "systemd" / name)
    write(payload / "config/ports.json", '{"http":8093,"ssh":2224,"generation":1}\n')
    write(payload / "bin/wifi_daemon", "#!/bin/sh\necho wifi\n", 0o755)
    write(payload / "bin/dropbearmulti", "new dropbear\n", 0o755)
    write(payload / "meta/package.env", "ID=wifi\nVERSION=0.9.0\nHTTP_PORT=8093\n"
                                         "SSH_PORT=2224\n")
    write(payload / "README.txt", "wifi migration payload\n")
    (payload / "migrate").mkdir()
    shutil.copyfile(PKG / "migrate/wifi_migrate.sh", payload / "migrate/wifi_migrate.sh")
    (payload / "migrate/wifi_migrate.sh").chmod(0o755)
    prior = {
        "WIFI1B_DAEMON": [sha256(root / "rw_data/wifi1b/wifi1b_daemon")],
        "WIFI1B_QMLPATCH": [sha256(root / "rw_data/wifi1b/bin/wifi1b_qmlpatch")],
        "WIFI1B_DROPBEAR": [sha256(root / "rw_data/wifi1b/bin/dropbearmulti")],
    }
    prior_file = tmp / "prior.json"
    write(prior_file, json.dumps(prior, sort_keys=True))
    inventory = payload / "inventory/wifi1b.inventory.tsv"
    inventory.parent.mkdir(parents=True)
    subprocess.run([sys.executable, str(PKG / "scripts/generate_inventory.py"),
                    "--legacy-root", str(LEGACY), "--prior-map", str(prior_file),
                    "--out", str(inventory), "--strict"],
                   check=True, capture_output=True, text=True)
    return payload


def run_driver(tmp: Path, root: Path, payload: Path, *args: str,
               radio_on: bool = False) -> subprocess.CompletedProcess:
    if radio_on:
        write(root / "radio_on", "1\n")
    else:
        (root / "radio_on").unlink(missing_ok=True)
    env = dict(os.environ, FAKE_STATE=str(tmp / "state"))
    command = [
        "sh", str(payload / "migrate/wifi_migrate.sh"),
        "--root", str(root), "--payload", str(payload),
        "--inventory", str(payload / "inventory/wifi1b.inventory.tsv"),
        "--backup-root", str(root / "rw_data/.scourge-wifi-migration"),
        "--registry-root", str(root / "rw_data/scourge/ui"),
        "--systemctl", str(root / "bin/systemctl"), "--no-restart",
        *args,
    ]
    return subprocess.run(command, env=env, capture_output=True, text=True)


def status(proc: subprocess.CompletedProcess) -> dict[str, str]:
    result = {}
    for line in proc.stdout.splitlines():
        if "=" in line:
            key, value = line.split("=", 1)
            result[key] = value
    return result


class MigrationTests(unittest.TestCase):
    def setUp(self) -> None:
        self.tmp = Path(tempfile.mkdtemp(prefix="wifi-migrate-", dir="/tmp/opencode"))
        self.root = build_fixture(self.tmp)
        self.payload = build_payload(self.tmp, self.root)

    def tearDown(self) -> None:
        shutil.rmtree(self.tmp, ignore_errors=True)

    def test_fresh_is_noop(self) -> None:
        shutil.rmtree(self.root / "rw_data/wifi1b")
        for name in ACCOUNT_LINES:
            path = self.root / "etc" / name
            lines = [line for line in path.read_text(encoding="utf-8").splitlines()
                     if not line.startswith("wifi1b:")]
            write(path, "\n".join(lines) + "\n")
        (self.root / "etc/systemd/system/wifi1b-daemon.service").unlink()
        proc = run_driver(self.tmp, self.root, self.payload, "--dry-run")
        self.assertEqual(status(proc).get("status"), "FRESH", proc.stdout + proc.stderr)
        self.assertFalse((self.root / "rw_data/wifi").exists())
        self.assertFalse((self.root / "rw_data/.scourge-wifi-migration").exists())

    def test_dry_run_writes_nothing(self) -> None:
        before = (self.root / "rw_data/wifi1b/config.conf").read_text(encoding="utf-8")
        proc = run_driver(self.tmp, self.root, self.payload, "--dry-run")
        self.assertEqual(status(proc).get("status"), "OK", proc.stdout + proc.stderr)
        self.assertEqual(status(proc).get("mode"), "dry-run")
        self.assertFalse((self.root / "rw_data/.scourge-wifi-migration").exists())
        self.assertFalse((self.root / "rw_data/wifi").exists())
        self.assertEqual((self.root / "rw_data/wifi1b/config.conf").read_text(encoding="utf-8"),
                         before)

    def test_apply_and_marker_guard(self) -> None:
        proc = run_driver(self.tmp, self.root, self.payload, "--approve")
        result = status(proc)
        self.assertEqual(result.get("status"), "OK", proc.stdout + proc.stderr)
        root = self.root
        self.assertTrue((root / "rw_data/wifi").is_dir())
        self.assertFalse((root / "rw_data/wifi1b").exists())
        self.assertEqual((root / "rw_data/wifi/config.conf").read_text(encoding="utf-8"),
                         "ssid=OwnerNetwork\n")
        passwd = (root / "etc/passwd").read_text(encoding="utf-8")
        self.assertIn("wifi:x:0:0:WiFi:/rw_data/wifi/home:/bin/sh", passwd)
        self.assertNotIn("wifi1b:", passwd)
        self.assertIn("wifi:!:19000:0:99999:7:::",
                      (root / "etc/shadow").read_text(encoding="utf-8"))
        unit = (root / "etc/systemd/system/wifi-daemon.service").read_text(encoding="utf-8")
        self.assertIn("/rw_data/wifi/wifi_daemon", unit)
        self.assertFalse((root / "etc/systemd/system/wifi1b-daemon.service").exists())
        self.assertTrue((root / "app/share/AppHomeScreen/qml_eco3.0/HomeScreen/"
                               "scourge-packages/wifi/Page.qml").is_file())
        self.assertFalse((root / "app/share/AppHomeScreen/qml_eco3.0/HomeScreen/"
                                "Wifi1bPage.qml").exists())
        for rel in SHARED:
            data = (root / "app/share/AppHomeScreen/qml_eco3.0" / rel).read_text(encoding="utf-8")
            self.assertNotIn("WIFI1B", data)
        self.assertTrue((root / "rw_data/wifi/.scourge-wifi-package").is_file())
        registry = json.loads((root / "rw_data/scourge/ui/registry.json").read_text(encoding="utf-8"))
        self.assertEqual(registry["manifests"][0]["id"], "wifi")
        self.assertEqual((root / "rw_data/wifi/wifi_daemon").read_bytes(),
                         (self.payload / "bin/wifi_daemon").read_bytes())
        log = (self.tmp / "state/log").read_text(encoding="utf-8")
        self.assertIn("stop wifi1b-daemon.service", log)
        self.assertIn("disable wifi1b-daemon.service", log)
        self.assertIn("enable wifi-daemon.service", log)
        self.assertIn("start wifi-daemon.service", log)
        again = run_driver(self.tmp, self.root, self.payload, "--approve")
        self.assertEqual(status(again).get("status"), "ALREADY_MIGRATED",
                         again.stdout + again.stderr)

    def test_rollback_restores_wifi1b_only(self) -> None:
        proc = run_driver(self.tmp, self.root, self.payload, "--approve")
        self.assertEqual(status(proc).get("status"), "OK", proc.stdout + proc.stderr)
        rollback = run_driver(self.tmp, self.root, self.payload, "--rollback", "--approve")
        result = status(rollback)
        self.assertEqual(result.get("status"), "ROLLED_BACK",
                         rollback.stdout + rollback.stderr)
        root = self.root
        self.assertTrue((root / "rw_data/wifi1b/wifi1b_daemon").is_file())
        self.assertFalse((root / "rw_data/wifi").exists())
        self.assertIn("wifi1b:x:0:0:WiFi2:/rw_data/wifi1b/home:/bin/sh",
                      (root / "etc/passwd").read_text(encoding="utf-8"))
        self.assertTrue((root / "etc/systemd/system/wifi1b-daemon.service").is_file())
        self.assertFalse((root / "etc/systemd/system/wifi-daemon.service").exists())
        self.assertTrue((root / "app/share/AppHomeScreen/qml_eco3.0/HomeScreen/"
                               "Wifi1bPage.qml").is_file())
        self.assertFalse((root / "app/share/AppHomeScreen/qml_eco3.0/HomeScreen/"
                                "scourge-packages/wifi/Page.qml").exists())
        self.assertFalse((root / "rw_data/wifi/.scourge-wifi-package").exists())
        self.assertFalse((root / "app/share/AppHomeScreen/qml_eco3.0/HomeScreen/"
                                "WifiPage.qml").exists())

    def test_old_wifi_active_blocks(self) -> None:
        write(self.root / "etc/systemd/system/wifi-daemon.service", "[Unit]\n")
        write(self.tmp / "state/active.wifi", "1\n")
        proc = run_driver(self.tmp, self.root, self.payload, "--approve")
        result = status(proc)
        self.assertEqual(result.get("status"), "BLOCKED", proc.stdout + proc.stderr)
        self.assertEqual(result.get("reason"), "old-wifi-active")
        self.assertFalse((self.root / "rw_data/.scourge-wifi-migration").exists())

    def test_old_wifi_present_blocks(self) -> None:
        write(self.root / "etc/systemd/system/wifi-daemon.service", "[Unit]\n")
        proc = run_driver(self.tmp, self.root, self.payload, "--approve")
        self.assertEqual(status(proc).get("status"), "BLOCKED", proc.stdout + proc.stderr)
        self.assertEqual(status(proc).get("reason"), "old-wifi-present")

    def test_rw_data_wifi_collision_blocks(self) -> None:
        (self.root / "rw_data/wifi").mkdir(parents=True)
        proc = run_driver(self.tmp, self.root, self.payload, "--approve")
        result = status(proc)
        self.assertEqual(result.get("status"), "BLOCKED", proc.stdout + proc.stderr)
        self.assertEqual(result.get("reason"), "rw_data_wifi_collision")

    def test_inventory_mismatch_blocks(self) -> None:
        write(self.root / "rw_data/wifi1b/wifi1b_daemon", "#!/bin/sh\necho changed\n", 0o755)
        proc = run_driver(self.tmp, self.root, self.payload, "--approve")
        result = status(proc)
        self.assertEqual(result.get("status"), "BLOCKED", proc.stdout + proc.stderr)
        self.assertEqual(result.get("reason"), "inventory-mismatch")

    def test_unresolved_inventory_blocks(self) -> None:
        inventory = self.payload / "inventory/wifi1b.inventory.tsv"
        text = inventory.read_text(encoding="utf-8").replace(
            sha256(self.root / "rw_data/wifi1b/wifi1b_daemon"),
            "__PRIOR_WIFI1B_DAEMON__")
        inventory.write_text(text, encoding="utf-8")
        proc = run_driver(self.tmp, self.root, self.payload, "--approve")
        result = status(proc)
        self.assertEqual(result.get("status"), "BLOCKED", proc.stdout + proc.stderr)
        self.assertEqual(result.get("reason"), "inventory-unresolved")

    def test_qml_ledger_missing_blocks(self) -> None:
        (self.root / "rw_data/wifi1b/backup/latest/transaction/files").unlink()
        proc = run_driver(self.tmp, self.root, self.payload, "--approve")
        result = status(proc)
        self.assertEqual(result.get("status"), "BLOCKED", proc.stdout + proc.stderr)
        self.assertEqual(result.get("reason"), "qml-ledger-missing")

    def test_unknown_managed_qml_blocks(self) -> None:
        write(self.root / "app/share/AppHomeScreen/qml_eco3.0/component/Wifi1bExtra.qml",
              "// extra\n")
        proc = run_driver(self.tmp, self.root, self.payload, "--approve")
        result = status(proc)
        self.assertEqual(result.get("status"), "BLOCKED", proc.stdout + proc.stderr)
        self.assertEqual(result.get("reason"), "unknown-managed-qml")

    def test_radio_on_fails_and_rolls_back(self) -> None:
        proc = run_driver(self.tmp, self.root, self.payload, "--approve", radio_on=True)
        self.assertIn("status=FAIL", proc.stdout, proc.stdout + proc.stderr)
        self.assertTrue((self.root / "rw_data/wifi1b").is_dir())
        self.assertFalse((self.root / "rw_data/wifi").exists())


class DualMigrationTests(unittest.TestCase):
    """Dual case: old WiFi archived, Wifi1b adopted, then rename and rollback."""

    def setUp(self) -> None:
        self.tmp = Path(tempfile.mkdtemp(prefix="wifi-dual-", dir="/tmp/opencode"))
        self.root = build_dual_fixture(self.tmp)
        self.payload = build_payload(self.tmp, self.root)
        root = self.root
        self.data_before = tree_state(root / "rw_data/wifi1b")
        self.accounts_before = {name: file_state(root / "etc" / name)
                                for name in ACCOUNT_LINES}
        self.unit_before = file_state(
            root / "etc/systemd/system/wifi1b-daemon.service")
        self.mdns_before = file_state(
            root / "etc/systemd/system/carplay_mdnsd.service.d/"
                   "60-wifi1b-foreground.conf")
        self.connman_before = file_state(
            root / "etc/systemd/system/connman.service.d/60-scourge-nodevice.conf")
        qml = root / "app/share/AppHomeScreen/qml_eco3.0"
        self.qml_before = {rel: file_state(qml / rel)
                           for rel in LEGACY_QML_FILES + SHARED}
        self.assets_before = tree_state(root / "app/share/AppHomeScreen/wifi1b")
        self.state_before = tree_state(root / "rw_data/scourge/state")
        self.backups_before = tree_state(root / "rw_data/scourge/backups")
        self.services_before = service_state(self.tmp)
        self.archive_before = tree_state(self.tmp / "stick")

    def tearDown(self) -> None:
        shutil.rmtree(self.tmp, ignore_errors=True)

    def apply(self) -> subprocess.CompletedProcess:
        proc = run_driver(self.tmp, self.root, self.payload, "--approve")
        self.assertEqual(status(proc).get("status"), "OK", proc.stdout + proc.stderr)
        return proc

    def rollback(self) -> subprocess.CompletedProcess:
        return run_driver(self.tmp, self.root, self.payload, "--rollback", "--approve")

    def journal(self) -> Path:
        marker = (self.root / "rw_data/wifi/.scourge-wifi-package").read_text(
            encoding="utf-8")
        line = [entry for entry in marker.splitlines()
                if entry.startswith("journal=")][0]
        return Path(line.split("=", 1)[1])

    def assert_manager_untouched(self) -> None:
        self.assertEqual(tree_state(self.root / "rw_data/scourge/state"),
                         self.state_before)
        self.assertEqual(tree_state(self.root / "rw_data/scourge/backups"),
                         self.backups_before)

    def old_wifi_hashes(self) -> set[str]:
        return {sha256(path) for path in (self.tmp / "stick").rglob("*")
                if path.is_file() and not path.is_symlink()}

    def live_hashes(self) -> set[str]:
        return {sha256(path) for path in self.root.rglob("*")
                if path.is_file() and not path.is_symlink()}

    def test_dual_apply_migrates_to_new_namespace(self) -> None:
        root = self.root
        self.assertFalse((root / "etc/systemd/system/wifi-daemon.service").exists())
        self.assertFalse((root / "rw_data/wifi").exists())
        self.assertFalse((root / "app/share/AppHomeScreen/qml_eco3.0/HomeScreen/"
                                  "WifiPage.qml").exists())
        self.assertEqual(self.old_wifi_hashes() & self.live_hashes(), set())
        proc = self.apply()
        self.assertEqual(status(proc).get("migrated_from"), "wifi1b")
        self.assertTrue((root / "rw_data/wifi").is_dir())
        self.assertFalse((root / "rw_data/wifi1b").exists())
        marker = (root / "rw_data/wifi/.scourge-wifi-package").read_text(encoding="utf-8")
        self.assertIn("package=wifi", marker)
        self.assertIn("lineage=scourge.wifi", marker)
        self.assertIn("migrated_from=wifi1b", marker)
        self.assertTrue(self.journal().is_dir())
        passwd = (root / "etc/passwd").read_text(encoding="utf-8")
        self.assertIn("wifi:x:0:0:WiFi:/rw_data/wifi/home:/bin/sh", passwd)
        self.assertNotIn("wifi1b:", passwd)
        self.assertEqual(sum(line.startswith("car:") for line in passwd.splitlines()), 1)
        shadow = (root / "etc/shadow").read_text(encoding="utf-8")
        self.assertIn("wifi:!:19000:0:99999:7:::", shadow)
        self.assertEqual(sum(line.startswith("car:") for line in shadow.splitlines()), 1)
        unit = (root / "etc/systemd/system/wifi-daemon.service").read_text(encoding="utf-8")
        self.assertIn("/rw_data/wifi/wifi_daemon", unit)
        self.assertFalse((root / "etc/systemd/system/wifi1b-daemon.service").exists())
        self.assertTrue((root / "etc/systemd/system/carplay_mdnsd.service.d/"
                                 "60-wifi-foreground.conf").is_file())
        self.assertFalse((root / "etc/systemd/system/carplay_mdnsd.service.d/"
                                  "60-wifi1b-foreground.conf").exists())
        qml = root / "app/share/AppHomeScreen/qml_eco3.0"
        self.assertTrue((qml / "HomeScreen/scourge-packages/wifi/Page.qml").is_file())
        for rel in LEGACY_QML_FILES:
            self.assertFalse((qml / rel).exists(), rel)
        for rel in SHARED:
            self.assertNotIn("WIFI1B", (qml / rel).read_text(encoding="utf-8"), rel)
        self.assertFalse((root / "app/share/AppHomeScreen/wifi1b").exists())
        registry = json.loads((root / "rw_data/scourge/ui/registry.json").read_text(
            encoding="utf-8"))
        self.assertEqual(registry["manifests"][0]["id"], "wifi")
        self.assertEqual(service_state(self.tmp), {
            "active.wifi1b": "0", "enabled.wifi1b": "0",
            "active.wifi": "1", "enabled.wifi": "1"})
        # The adoption receipt/snapshot and the one-way archive are untouched.
        self.assert_manager_untouched()
        self.assertEqual(tree_state(self.tmp / "stick"), self.archive_before)

    def test_dual_rollback_restores_only_wifi1b(self) -> None:
        self.apply()
        rollback = self.rollback()
        result = status(rollback)
        self.assertEqual(result.get("status"), "ROLLED_BACK", rollback.stdout + rollback.stderr)
        self.assertEqual(result.get("restored"), "wifi1b")
        self.assertEqual(result.get("old_wifi_restored"), "0")
        root = self.root
        # Owner data, account lines and effective unit state, exactly.
        self.assertEqual(tree_state(root / "rw_data/wifi1b"), self.data_before)
        for name, expected in self.accounts_before.items():
            self.assertEqual(file_state(root / "etc" / name), expected, name)
        passwd = (root / "etc/passwd").read_text(encoding="utf-8")
        self.assertFalse([line for line in passwd.splitlines()
                          if line.startswith("wifi:")])
        self.assertEqual(sum(line.startswith("car:") for line in passwd.splitlines()), 1)
        self.assertEqual(file_state(root / "etc/systemd/system/wifi1b-daemon.service"),
                         self.unit_before)
        self.assertEqual(file_state(root / "etc/systemd/system/carplay_mdnsd.service.d/"
                                          "60-wifi1b-foreground.conf"), self.mdns_before)
        self.assertFalse((root / "etc/systemd/system/carplay_mdnsd.service.d/"
                                  "60-wifi-foreground.conf").exists())
        self.assertEqual(file_state(root / "etc/systemd/system/connman.service.d/"
                                          "60-scourge-nodevice.conf"), self.connman_before)
        qml = root / "app/share/AppHomeScreen/qml_eco3.0"
        for rel, expected in self.qml_before.items():
            self.assertEqual(file_state(qml / rel), expected, rel)
        self.assertEqual(tree_state(root / "app/share/AppHomeScreen/wifi1b"),
                         self.assets_before)
        # New namespace, marker and package tree are gone.
        self.assertFalse((root / "rw_data/wifi").exists())
        self.assertFalse((root / "etc/systemd/system/wifi-daemon.service").exists())
        self.assertFalse((qml / "HomeScreen/scourge-packages/wifi").exists())
        self.assertFalse((root / "app/share/scourge/packages/wifi").exists())
        self.assertFalse((root / "rw_data/scourge/ui/registry.json").exists())
        self.assertEqual(service_state(self.tmp), self.services_before)
        self.assert_manager_untouched()
        # Old WiFi is never resurrected: no bytes, unit, page or tile.
        self.assertFalse((qml / "HomeScreen/WifiPage.qml").exists())
        self.assertFalse((qml / "component/WifiTile.qml").exists())
        for rel in SHARED:
            self.assertNotIn("WIFI_PAYLOAD_260128",
                             (qml / rel).read_text(encoding="utf-8"), rel)
        self.assertEqual(self.old_wifi_hashes() & self.live_hashes(), set())
        self.assertEqual(tree_state(self.tmp / "stick"), self.archive_before)

    def test_dual_rollback_without_snapshot_fails_closed(self) -> None:
        self.apply()
        journal = self.journal()
        migrated = tree_state(self.root / "rw_data/wifi")
        accounts = {name: file_state(self.root / "etc" / name)
                    for name in ACCOUNT_LINES}
        shutil.rmtree(journal / "data/wifi1b")
        rollback = self.rollback()
        result = status(rollback)
        self.assertEqual(rollback.returncode, 2, rollback.stdout + rollback.stderr)
        self.assertEqual(result.get("status"), "BLOCKED")
        self.assertEqual(result.get("reason"), "rollback-snapshot-missing")
        # Nothing is restored or deleted: the migrated state stays whole.
        self.assertEqual(tree_state(self.root / "rw_data/wifi"), migrated)
        self.assertFalse((self.root / "rw_data/wifi1b").exists())
        self.assertTrue((self.root / "rw_data/wifi/.scourge-wifi-package").is_file())
        self.assertTrue((self.root / "etc/systemd/system/wifi-daemon.service").is_file())
        self.assertFalse((self.root / "etc/systemd/system/wifi1b-daemon.service").exists())
        for name, expected in accounts.items():
            self.assertEqual(file_state(self.root / "etc" / name), expected, name)
        self.assertEqual(service_state(self.tmp), {
            "active.wifi1b": "0", "enabled.wifi1b": "0",
            "active.wifi": "1", "enabled.wifi": "1"})
        self.assertTrue((self.root / "app/share/AppHomeScreen/qml_eco3.0/HomeScreen/"
                                       "scourge-packages/wifi/Page.qml").is_file())
        self.assertFalse((self.root / "etc/systemd/system/"
                                   "carplay_mdnsd.service.d/60-wifi1b-foreground.conf").exists())

    def test_dual_reapply_after_rollback(self) -> None:
        self.apply()
        first = self.journal()
        self.assertEqual(status(self.rollback()).get("status"), "ROLLED_BACK")
        self.assertFalse((self.root / "rw_data/wifi").exists())
        self.apply()
        second = self.journal()
        self.assertNotEqual(second, first)
        self.assertTrue(second.is_dir())
        self.assertFalse((self.root / "rw_data/wifi1b").exists())
        self.assertEqual((self.root / "rw_data/wifi/wifi_daemon").read_bytes(),
                         (self.payload / "bin/wifi_daemon").read_bytes())
        self.assertNotIn("wifi1b:", (self.root / "etc/passwd").read_text(encoding="utf-8"))
        self.assertEqual(service_state(self.tmp), {
            "active.wifi1b": "0", "enabled.wifi1b": "0",
            "active.wifi": "1", "enabled.wifi": "1"})
        # The reapply snapshot is clean: rolling it back is exact again.
        rollback = self.rollback()
        self.assertEqual(status(rollback).get("status"), "ROLLED_BACK",
                         rollback.stdout + rollback.stderr)
        self.assertEqual(tree_state(self.root / "rw_data/wifi1b"), self.data_before)
        self.assertEqual(service_state(self.tmp), self.services_before)
        self.assertFalse((self.root / "rw_data/wifi").exists())
        self.assertFalse((self.root / "etc/systemd/system/wifi-daemon.service").exists())


if __name__ == "__main__":
    unittest.main(verbosity=2)
