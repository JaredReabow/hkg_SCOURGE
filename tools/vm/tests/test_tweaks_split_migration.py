#!/usr/bin/env python3
# SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
# SPDX-License-Identifier: AGPL-3.0-only
"""Synthetic manager test for the TS6 Tweaks split migration.

No OEM bytes or real hashes are used. The fixture models the legacy
installer's actual backup layout (``backup/latest/HomeScreen``,
``backup/latest/component/common``, ``backup/latest/AppStandbyClock`` and
``backup/wrandr.orig``), a disposable legacy tree, real split bundles built
from the package manifests, and a disposable SCOURGE_ROOT/SCOURGE_FS_ROOT.
"""
from __future__ import annotations

import importlib.util
import json
import os
import shutil
import stat
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path
from unittest import mock

VM = Path(__file__).resolve().parent.parent
REPO = VM.parent.parent
sys.path.insert(0, str(VM))
from harness.package_manager import Fixture, make_gates, sha256  # noqa: E402

REAL_FIRMWARE = "NE_E.EUR.S5W_L.001.001.260128"
MIGRATION = REPO / "packages/tweaks/migration/tweaks_split_migrate.py"
# Prefer a tmpfs scratch root: the manager's adoption preflight reads
# statvfs inodes and btrfs reports f_favail=0 (unlimited, not full).
TMP_ROOT = Path("/tmp/opencode") if Path("/tmp/opencode").is_dir() else None


def load_plan_helpers():
    path = REPO / "packages/common/test_tweaks_platform_plan.py"
    spec = importlib.util.spec_from_file_location("tweaks_plan", path)
    module = importlib.util.module_from_spec(spec)
    assert spec.loader is not None
    spec.loader.exec_module(module)
    return module


def write(root: Path, path: str, data: bytes) -> Path:
    target = root / path.lstrip("/")
    target.parent.mkdir(parents=True, exist_ok=True)
    target.write_bytes(data)
    return target


def load_migration_module():
    spec = importlib.util.spec_from_file_location("tweaks_split_migrate", MIGRATION)
    module = importlib.util.module_from_spec(spec)
    assert spec.loader is not None
    spec.loader.exec_module(module)
    return module


class UnitSystemctl:
    """Per-unit stateful systemctl replacement for the migration test."""

    def __init__(self, root: Path) -> None:
        self.root = Path(root)
        self.root.mkdir(parents=True, exist_ok=True)
        self.script = self.root / "systemctl"
        self.log = self.root / "systemctl.log"
        self.stuck_stop = self.root / "stuck-stop"
        self.script.write_text(f"""#!/bin/sh
echo "$@" >> {self.log}
cmd=$1
shift
unit=""
quiet=0
for arg in "$@"; do
  unit="$arg"
  [ "$arg" = "--quiet" ] && quiet=1
done
case "$cmd" in
  is-enabled) test -f "{self.root}/enabled-$unit" ;;
  is-active)
    if test -f "{self.root}/active-$unit"; then
      [ "$quiet" = 1 ] || echo active
      exit 0
    else
      [ "$quiet" = 1 ] || echo inactive
      exit 3
    fi
    ;;
  enable) touch "{self.root}/enabled-$unit" ;;
  disable) rm -f "{self.root}/enabled-$unit" ;;
  start|restart) touch "{self.root}/active-$unit" ;;
  stop)
    test -f "{self.stuck_stop}" && exit 0
    rm -f "{self.root}/active-$unit"
    ;;
  daemon-reload) ;;
  *) exit 2 ;;
esac
""")
        self.script.chmod(0o755)

    def _path(self, kind: str, unit: str) -> Path:
        return self.root / f"{kind}-{unit}"

    def set_state(self, unit: str, *, enabled: bool, active: bool) -> None:
        for kind, present in (("enabled", enabled), ("active", active)):
            path = self._path(kind, unit)
            if present:
                path.write_text("")
            else:
                path.unlink(missing_ok=True)

    def state(self, unit: str) -> tuple[bool, bool]:
        return (self._path("enabled", unit).is_file(),
                self._path("active", unit).is_file())

    def stop(self, unit: str) -> None:
        """Stop through the fake, as the owner/migration would."""
        proc = subprocess.run([str(self.script), "stop", unit],
                              text=True, capture_output=True)
        if proc.returncode != 0:
            raise AssertionError(f"fake stop {unit} failed: {proc.stderr}")

    def calls(self) -> list[str]:
        if not self.log.exists():
            return []
        return self.log.read_text().splitlines()


class TweaksSplitMigrationTest(unittest.TestCase):
    SHARED = [
        "HomeScreen/QHMI_HomeScreenMain_Advanced.qml",
        "HomeScreen/QHMI_HomeScreenMain_Wide.qml",
        "HomeScreen/Screen_HomeScreen_AllMenus.qml",
        "HomeScreen/Screen_HomeScreen_Submenu_Setup.qml",
        "component/QCustomizedMenuListAllowEmpty.qml",
        "component/common/Q_ThemeImage.qml",
    ]
    STANDBY_BASES = ["qml_eco3.0", "new_qml", "qml_genesis"]
    STANDBY = [
        "main.qml",
        "Screen_AppStandbyClock_Confirm.qml",
        "Screen_AppStandbyClock_Confirm_Profile.qml",
    ]
    PAGES = [
        "HomeScreen/TweaksPage.qml",
        "HomeScreen/RebootPage.qml",
        "component/TweaksTile.qml",
        "component/RebootTile.qml",
        "component/TweaksSwitch.qml",
        "component/TweaksButton.qml",
        "component/TweaksZonePicker.qml",
    ]

    def setUp(self) -> None:
        self.tmp = Path(tempfile.mkdtemp(prefix="tweaks-migrate.", dir=TMP_ROOT))
        self.systemctl = UnitSystemctl(self.tmp / "systemctl")
        self.fixture = Fixture(self.tmp / "fixture", systemctl=self.systemctl)
        self.systemctl.set_state("tweaks-daemon.service",
                                 enabled=True, active=True)
        self.fixture.gates = make_gates(
            self.fixture.root / "gates.json", firmware=REAL_FIRMWARE)
        gates = json.loads(self.fixture.gates.read_text())
        gates["limits"]["max_payload_file_bytes"] = 32 * 1024 * 1024
        gates["limits"]["max_total_backup_bytes"] = 64 * 1024 * 1024
        self.fixture.gates.write_text(json.dumps(gates, indent=2) + "\n")
        self.fixture.parked()
        self.plan_helpers = load_plan_helpers()
        for command in (
            ["sh", str(REPO / "packages/tweaks-core/scripts/build_payload.sh")],
            ["sh", str(REPO / "packages/tweaks-host/scripts/build_payload.sh")],
            ["sh", str(REPO / "packages/reboot/scripts/build_payload.sh")],
        ):
            env = dict(os.environ)
            env["SKIP_PERSIST"] = "1"
            subprocess.run(command, check=True, env=env,
                           stdout=subprocess.DEVNULL)
        self.bundles = self.tmp / "bundles"
        self.bundle_paths = {
            package: self.plan_helpers.build_bundle(package, self.bundles)
            for package in self.plan_helpers.PACKAGES
        }
        self.fixture.write_oem_layout([])
        self.legacy = self._legacy_tree()
        self.spec = self.tmp / "migration.json"
        self.spec.write_text(json.dumps(self._spec(), indent=2) + "\n")

    def tearDown(self) -> None:
        shutil.rmtree(self.tmp, ignore_errors=True)

    def _legacy_tree(self) -> dict:
        fs = self.fixture.fs
        backup = fs / "rw_data/tweaks/backup"
        shared = {}
        for rel in self.SHARED:
            legacy = b"legacy-" + rel.encode()
            stock = b"stock-" + rel.encode()
            path = write(fs, f"app/share/AppHomeScreen/qml_eco3.0/{rel}", legacy)
            stock_path = write(backup, f"latest/{rel}", stock)
            shared[rel] = {"path": path, "legacy": legacy, "stock": stock,
                           "stock_path": stock_path}
        standby = {}
        for base in self.STANDBY_BASES:
            for name in self.STANDBY:
                key = f"{base}/{name}"
                legacy = b"legacy-standby-" + key.encode()
                stock = b"stock-standby-" + key.encode()
                path = write(fs, f"app/share/AppStandbyClock/{key}", legacy)
                stock_path = write(backup, f"latest/AppStandbyClock/{key}", stock)
                standby[key] = {"path": path, "legacy": legacy, "stock": stock,
                                "stock_path": stock_path}
        pages = {
            rel: write(fs, f"app/share/AppHomeScreen/qml_eco3.0/{rel}",
                       b"legacy-" + rel.encode())
            for rel in self.PAGES
        }
        assets = fs / "app/share/AppHomeScreen/tweaks"
        assets.mkdir(parents=True)
        for name in ("tweaks_icon_n.png", "tweaks_icon_d.png",
                     "reboot_icon_n.png", "reboot_icon_d.png"):
            (assets / name).write_bytes(b"legacy-" + name.encode())
        daemon = write(fs, "rw_data/tweaks/tweaks_daemon", b"legacy-daemon")
        persist = write(fs, "rw_data/tweaks/tweaks_persist", b"legacy-persist")
        config = write(fs, "rw_data/tweaks/config.conf",
                       b"config_version=2\ncluster_fix=1\ndeep_red=0\n")
        unit = write(fs, "etc/systemd/system/tweaks-daemon.service", b"legacy-unit")
        wrapper = write(fs, "usr/bin/wrandr", b"legacy-wrapper")
        real = write(fs, "usr/bin/wrandr.real", b"vendor-real")
        stock_wrandr = write(backup, "wrandr.orig", b"stock-wrandr")

        def pinned(path: Path) -> dict:
            """Exact schema-2 file pin: path, hash, size and real mode."""
            return {
                "path": "/" + path.relative_to(fs).as_posix(),
                "sha256": sha256(path.read_bytes()),
                "size": path.stat().st_size,
                "mode": stat.S_IMODE(path.stat().st_mode),
            }

        catalog = {
            "schema": 2,
            "packages": [{
                "legacy_id": "tweaks",
                "package": "tweaks-legacy",
                "version": "0.1.0",
                "lineage": "scourge.tweaks",
                "display_name": "Tweaks (legacy)",
                "inventory_path": "/rw_data/tweaks",
                "service": "tweaks-daemon.service",
                "service_probe": None,
                "sets": [{
                    "set_id": "tweaks-0.1.0",
                    "set_source": "owner-asset:"
                                  + sha256(b"tweaks legacy owner asset"),
                    "capture_status": "captured",
                    "files": [pinned(daemon), pinned(persist)],
                    "external_files": [],
                    "owner_links": [],
                    "owner_data": ["/rw_data/tweaks"],
                    "accounts": [],
                }],
                "host_variants": [],
                "restore_source": "/media/tweaks-restore.bin",
                "migration": {},
                "provides": [],
            }],
        }
        (self.fixture.state / "legacy_catalog.json").write_text(
            json.dumps(catalog, indent=2) + "\n")
        return {
            "shared": shared, "standby": standby, "pages": pages,
            "assets": assets, "daemon": daemon, "persist": persist,
            "config": config, "unit": unit, "wrapper": wrapper, "real": real,
            "stock_wrandr": stock_wrandr,
        }

    def _spec(self) -> dict:
        shared = self.legacy["shared"]
        standby = self.legacy["standby"]
        retire = [
            {"path": "/rw_data/tweaks/tweaks_daemon", "remove": True},
            {"path": "/rw_data/tweaks/tweaks_persist", "remove": True},
        ]
        for rel, item in shared.items():
            retire.append({
                "path": f"/app/share/AppHomeScreen/qml_eco3.0/{rel}",
                "restore": f"latest/{rel}",
                "sha256": sha256(item["stock"]),
            })
        for rel in self.PAGES:
            retire.append({
                "path": f"/app/share/AppHomeScreen/qml_eco3.0/{rel}",
                "remove": True,
            })
        retire.append({"path": "/app/share/AppHomeScreen/tweaks", "remove": True})
        for key, item in standby.items():
            retire.append({
                "path": f"/app/share/AppStandbyClock/{key}",
                "restore": f"latest/AppStandbyClock/{key}",
                "sha256": sha256(item["stock"]),
                "optional": True,
            })
        retire += [
            {"path": "/etc/systemd/system/tweaks-daemon.service", "remove": True},
            {"path": "/usr/bin/wrandr", "restore": "wrandr.orig",
             "sha256": sha256(b"stock-wrandr")},
            {"path": "/usr/bin/wrandr.real", "remove": True},
        ]
        bundles = [
            {"id": package, "path": str(self.bundle_paths[package])}
            for package in self.plan_helpers.PACKAGES
        ]
        return {
            "schema": 1,
            "legacy_id": "tweaks",
            "adopt_package": "tweaks-legacy",
            "marker": "/rw_data/tweaks/.scourge-split-v1",
            "stock_backup": "/rw_data/tweaks/backup",
            "config": "/rw_data/tweaks/config.conf",
            "legacy_service": "tweaks-daemon.service",
            "unsigned": True,
            "bundles": bundles,
            "retire": retire,
        }

    def run_migration(self, *args: str) -> subprocess.CompletedProcess:
        env = self.fixture.env()
        self.assertNotIn("SCOURGE_NO_SYSTEMD", env)
        env["SCOURGE_MANAGER_BIN"] = str(self.fixture.package_bin)
        return subprocess.run(
            [sys.executable, str(MIGRATION), "--spec", str(self.spec), *args],
            env=env, text=True, capture_output=True, timeout=120)

    def test_split_migration_snapshot_and_rollback(self) -> None:
        os.setxattr(self.legacy["daemon"],
                    "user.scourge-migration-test", b"preserved")
        before = sorted(
            path.relative_to(self.fixture.state)
            for path in self.fixture.state.rglob("*") if path.is_file())
        dry = self.run_migration("--json")
        self.assertEqual(dry.returncode, 0, dry.stderr)
        self.assertEqual(json.loads(dry.stdout)["status"], "dry-run")
        self.assertEqual(before, sorted(
            path.relative_to(self.fixture.state)
            for path in self.fixture.state.rglob("*") if path.is_file()))
        for package in self.plan_helpers.PACKAGES:
            self.assertIsNone(self.fixture.installed(package), package)
        self.assertIsNone(self.fixture.installed("tweaks-legacy"))
        self.assertEqual(
            self.systemctl.state("tweaks-daemon.service"), (True, True))

        applied = self.run_migration("--approve", "--json")
        self.assertEqual(applied.returncode, 0, applied.stderr)
        result = json.loads(applied.stdout)
        self.assertEqual(result["status"], "complete")
        self.assertTrue((self.fixture.fs / "rw_data/tweaks/.scourge-split-v1").is_file())
        self.assertEqual(
            self.systemctl.state("tweaks-daemon.service"), (False, False))
        calls = self.systemctl.calls()
        self.assertIn("disable tweaks-daemon.service", calls)
        self.assertIn("stop tweaks-daemon.service", calls)
        self.assertIn("config_version=3", self.legacy["config"].read_text())
        for rel, item in self.legacy["shared"].items():
            self.assertEqual(item["path"].read_bytes(), item["stock"], rel)
        for name, item in self.legacy["standby"].items():
            self.assertEqual(item["path"].read_bytes(), item["stock"], name)
        for rel, path in self.legacy["pages"].items():
            self.assertFalse(path.exists(), rel)
        self.assertFalse(self.legacy["assets"].exists())
        self.assertFalse(self.legacy["unit"].exists())
        self.assertFalse(self.legacy["daemon"].exists())
        self.assertFalse(self.legacy["persist"].exists())
        self.assertEqual(self.legacy["wrapper"].read_bytes(), b"stock-wrandr")
        self.assertFalse(self.legacy["real"].exists())
        layout = json.loads((self.fixture.state / "ui/layout.json").read_text())
        ids = [tile["tile_id"] for tile in layout["tiles"]]
        self.assertEqual(ids.count("tweaks"), 1, layout)
        self.assertEqual(ids.count("reboot"), 1, layout)
        self.assertTrue(all(tile["allow_driving"] for tile in layout["tiles"]),
                        layout)
        for package in self.plan_helpers.PACKAGES:
            self.assertIsNotNone(self.fixture.installed(package), package)
        adopted = self.fixture.installed("tweaks-legacy")
        self.assertIsNotNone(adopted)
        self.assertEqual(adopted["provenance"], "legacy-adopted")
        self.assertIn("plan_id", result["plans"][0])
        self.assertTrue((Path(result["snapshot"]) / "journal.json").is_file())

        # verify() must reject a legacy writer that is still active.
        migration_module = load_migration_module()
        migration_env = self.fixture.env()
        migration_env["SCOURGE_MANAGER_BIN"] = str(self.fixture.package_bin)
        with mock.patch.dict(os.environ, migration_env):
            migration = migration_module.Migration(
                self.spec, approve=False, rollback=False, unsigned=True,
                json_output=True)
            self.systemctl.set_state("tweaks-daemon.service",
                                     enabled=False, active=True)
            with self.assertRaises(migration_module.MigrationError):
                migration.verify()
            self.systemctl.set_state("tweaks-daemon.service",
                                     enabled=False, active=False)
            migration.verify()

        # Reboot independence in both directions, through the real manager.
        # The apply started the daemon; removal refuses a running declared unit.
        self.systemctl.set_state("reboot-daemon.service",
                                 enabled=False, active=False)
        self.fixture.remove("reboot")
        for package in self.plan_helpers.PACKAGES[:-1]:
            self.assertIsNotNone(self.fixture.installed(package), package)
        self.fixture.apply(self.bundle_paths["reboot"], allow_unsigned=True)
        self.assertIsNotNone(self.fixture.installed("reboot"))
        # Removal refuses a running declared unit; stop each package's unit
        # first, as the owner would through `/service`.
        for package in self.plan_helpers.PACKAGES[:-1]:
            receipt = self.fixture.installed(package) or {}
            for unit in receipt.get("services", []):
                self.systemctl.stop(unit)
        for package in reversed(self.plan_helpers.PACKAGES[:-1]):
            self.fixture.remove(package)
        self.assertIsNotNone(self.fixture.installed("reboot"))
        self.assertTrue(
            (self.fixture.fs / "app/share/scourge/packages/reboot/bin/reboot_daemon").is_file())

        blocked = self.run_migration("--approve", "--json")
        self.assertNotEqual(blocked.returncode, 0)
        self.assertIn("marker", blocked.stderr.lower())

        # Rollback removes the split packages; the migration must stop each
        # declared unit before asking the manager to remove it. Do not clear
        # the fake state here: that would mask the production bug.
        rollback_stops = {
            unit
            for package in self.plan_helpers.PACKAGES
            for unit in (self.fixture.installed(package) or {}).get("services", [])
        }
        self.assertTrue(rollback_stops, "the rollback fixture declares no units")
        self.systemctl.log.unlink(missing_ok=True)
        rolled = self.run_migration("--rollback", "--json")
        self.assertEqual(rolled.returncode, 0, rolled.stderr)
        self.assertEqual(
            self.systemctl.state("tweaks-daemon.service"), (True, True))
        calls = self.systemctl.calls()
        for unit in rollback_stops:
            self.assertIn(f"stop {unit}", calls,
                          f"rollback did not stop {unit}: {calls}")
        self.assertIn("enable tweaks-daemon.service", calls)
        self.assertIn("start tweaks-daemon.service", calls)
        self.assertFalse((self.fixture.fs / "rw_data/tweaks/.scourge-split-v1").exists())
        self.assertEqual(self.legacy["config"].read_text(),
                         "config_version=2\ncluster_fix=1\ndeep_red=0\n")
        for rel, item in self.legacy["shared"].items():
            self.assertEqual(item["path"].read_bytes(), item["legacy"], rel)
        for name, item in self.legacy["standby"].items():
            self.assertEqual(item["path"].read_bytes(), item["legacy"], name)
        for rel, path in self.legacy["pages"].items():
            self.assertEqual(path.read_bytes(), b"legacy-" + rel.encode(), rel)
        self.assertTrue(self.legacy["assets"].is_dir())
        self.assertEqual(self.legacy["daemon"].read_bytes(), b"legacy-daemon")
        self.assertEqual(
            os.getxattr(self.legacy["daemon"], "user.scourge-migration-test"),
            b"preserved")
        self.assertEqual(self.legacy["persist"].read_bytes(), b"legacy-persist")
        self.assertEqual(self.legacy["unit"].read_bytes(), b"legacy-unit")
        self.assertEqual(self.legacy["wrapper"].read_bytes(), b"legacy-wrapper")
        self.assertEqual(self.legacy["real"].read_bytes(), b"vendor-real")
        for package in self.plan_helpers.PACKAGES:
            self.assertIsNone(self.fixture.installed(package), package)
        self.assertIsNone(self.fixture.installed("tweaks-legacy"))

        # Negative preflight: missing OEM layout, catalog, bundle and stock
        # backup all stop before any writes.
        catalog = self.fixture.state / "legacy_catalog.json"
        catalog.rename(catalog.with_suffix(".off"))
        try:
            failed = self.run_migration("--json")
            self.assertNotEqual(failed.returncode, 0)
            self.assertIn("legacy catalog", failed.stderr)
        finally:
            catalog.with_suffix(".off").rename(catalog)
        first = self.bundle_paths[self.plan_helpers.PACKAGES[0]]
        first.rename(first.with_suffix(".off"))
        try:
            failed = self.run_migration("--json")
            self.assertNotEqual(failed.returncode, 0)
            self.assertIn("split bundle missing", failed.stderr)
        finally:
            first.with_suffix(".off").rename(first)
        stock = self.legacy["shared"]["component/common/Q_ThemeImage.qml"]["stock_path"]
        original = stock.read_bytes()
        stock.write_bytes(b"tampered")
        try:
            failed = self.run_migration("--json")
            self.assertNotEqual(failed.returncode, 0)
            self.assertIn("stock backup hash mismatch", failed.stderr)
        finally:
            stock.write_bytes(original)
        oem = self.fixture.state / "ui/oem_layout.json"
        oem.rename(oem.with_suffix(".off"))
        try:
            failed = self.run_migration("--json")
            self.assertNotEqual(failed.returncode, 0)
            self.assertIn("OEM layout", failed.stderr)
        finally:
            oem.with_suffix(".off").rename(oem)
        backup = self.fixture.fs / "rw_data/tweaks/backup"
        backup.rename(backup.with_suffix(".off"))
        try:
            failed = self.run_migration("--json")
            self.assertNotEqual(failed.returncode, 0)
            self.assertIn("stock backup", failed.stderr)
        finally:
            backup.with_suffix(".off").rename(backup)
        for script in ("run_stuff.sh", "run_stuff_restore.sh"):
            text = (REPO / "packages/tweaks/scripts" / script).read_text()
            self.assertIn(".scourge-split-v1", text)

    def test_spec_example_uses_the_real_legacy_backup_layout(self) -> None:
        spec = json.loads(
            (REPO / "packages/tweaks/migration/spec.example.json").read_text())
        self.assertEqual(spec["stock_backup"], "/rw_data/tweaks/backup")
        restores = [entry["restore"] for entry in spec["retire"]
                    if "restore" in entry]
        self.assertIn("wrandr.orig", restores)
        self.assertTrue(all(path.startswith("latest/") or path == "wrandr.orig"
                            for path in restores), restores)
        removed = {entry["path"] for entry in spec["retire"]
                   if entry.get("remove")}
        for rel in self.PAGES:
            self.assertIn(
                f"/app/share/AppHomeScreen/qml_eco3.0/{rel}", removed)
        self.assertIn("/app/share/AppHomeScreen/tweaks", removed)
        self.assertIn("/etc/systemd/system/tweaks-daemon.service", removed)
        for rel in self.SHARED:
            self.assertIn(
                f"/app/share/AppHomeScreen/qml_eco3.0/{rel}",
                {entry["path"] for entry in spec["retire"]
                 if "restore" in entry})
        standby = [path for path in restores if path.startswith(
            "latest/AppStandbyClock/")]
        self.assertEqual(len(standby), len(self.STANDBY_BASES) * len(self.STANDBY))

    def test_legacy_guard_blocks_before_log_truncation(self) -> None:
        rw = self.tmp / "guard-rw"
        usb = self.tmp / "guard-usb"
        rw.mkdir()
        usb.mkdir()
        (rw / ".scourge-split-v1").write_text("{}\n")
        env = dict(os.environ)
        env.update({
            "TWEAKS_RW_DIR": str(rw),
            "USB_DIR": str(usb),
            "TWEAKS_PATH": os.environ.get("PATH", "/bin:/usr/bin"),
        })
        for script in ("run_stuff.sh", "run_stuff_restore.sh"):
            log = rw / ("install.log" if script == "run_stuff.sh"
                        else "restore.log")
            log.write_text("previous-session\n")
            proc = subprocess.run(
                ["sh", str(REPO / "packages/tweaks/scripts" / script)],
                env=env, text=True, capture_output=True, timeout=30)
            self.assertNotEqual(proc.returncode, 0, script)
            self.assertIn("split marker",
                          (rw / "result.txt").read_text(), script)
            self.assertTrue(log.read_text().startswith("previous-session\n"),
                            f"{script} truncated {log}")


if __name__ == "__main__":
    unittest.main()
