#!/usr/bin/env python3
# SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
# SPDX-License-Identifier: AGPL-3.0-only
"""Composite Tweaks monolith -> split migration.

This is a first-party migration orchestrator over the real package manager.
It performs one verified legacy adoption, installs the split bundles in a
fixed order, retires the monolith's shared QML/daemon/unit, migrates the core
config version, publishes the registry/layout, and writes a split marker.
Every destructive step is journaled under ``SCOURGE_ROOT/backups/tweaks-split``
so ``--rollback`` can restore the monolith snapshot.

This tool does not claim car validation. Real inventory hashes and the OEM
layout capture are owner-supplied and must be generated from the owner's own
monolith; the checked-in fixture is synthetic.
"""
from __future__ import annotations

import argparse
import hashlib
import json
import os
import shutil
import subprocess
import sys
import time
from pathlib import Path
from typing import Any


class MigrationError(RuntimeError):
    pass


def sha256(path: Path) -> str:
    return hashlib.sha256(path.read_bytes()).hexdigest()


def load_json(path: Path) -> Any:
    return json.loads(path.read_text())


def write_json(path: Path, value: Any) -> None:
    path.parent.mkdir(parents=True, exist_ok=True)
    tmp = path.with_name(path.name + ".tmp")
    tmp.write_text(json.dumps(value, indent=2) + "\n")
    os.replace(tmp, path)


def copy_meta(source: Path, destination: Path) -> Path:
    shutil.copy2(source, destination)
    try:
        for name in os.listxattr(source):
            try:
                os.setxattr(destination, name, os.getxattr(source, name))
            except OSError:
                pass
    except OSError:
        pass
    return destination


def copytree_meta(source: Path, destination: Path) -> Path:
    shutil.copytree(source, destination, copy_function=copy_meta)
    return destination


def target_path(fs_root: Path, path: str) -> Path:
    if not path.startswith("/"):
        raise MigrationError(f"target path must be absolute: {path}")
    return fs_root / path.lstrip("/")


def find_manager() -> Path:
    configured = os.environ.get("SCOURGE_MANAGER_BIN")
    candidates = [
        Path(configured) if configured else None,
        Path(__file__).resolve().parents[2] / "manager/out/bin/scourge-pkg",
        Path("packages/manager/out/bin/scourge-pkg"),
    ]
    for candidate in candidates:
        if candidate and candidate.is_file():
            return candidate
    raise MigrationError("manager binary not found; set SCOURGE_MANAGER_BIN")


class Migration:
    def __init__(self, spec_path: Path, *, approve: bool, rollback: bool,
                 unsigned: bool, json_output: bool) -> None:
        self.spec_path = spec_path
        self.spec = load_json(spec_path)
        if self.spec.get("schema") != 1:
            raise MigrationError("migration spec schema must be 1")
        self.approve = approve
        self.rollback_requested = rollback
        self.unsigned = unsigned or self.spec.get("unsigned", False)
        self.json_output = json_output
        self.root = Path(os.environ.get("SCOURGE_ROOT", "/rw_data/scourge"))
        self.fs_root = Path(os.environ.get("SCOURGE_FS_ROOT", "/"))
        self.manager = find_manager()
        self.bundles = [
            (item["id"], Path(item["path"]))
            for item in self.spec.get("bundles", [])
        ]
        self.marker = target_path(self.fs_root, self.spec["marker"])
        self.stock_backup = target_path(self.fs_root, self.spec["stock_backup"])
        # The manager's layout capture lives under its state root, not the
        # target filesystem root.
        self.oem_layout = self.root / "ui" / "oem_layout.json"
        self.config = target_path(self.fs_root, self.spec["config"])
        self.legacy_service = self.spec.get("legacy_service", "")

    # ---- process helpers -------------------------------------------------
    def systemctl(self, *args: str, check: bool = False) -> subprocess.CompletedProcess:
        script = os.environ.get("SCOURGE_SYSTEMCTL")
        if script:
            cmd = [script, *args]
        elif os.environ.get("SCOURGE_NO_SYSTEMD"):
            return subprocess.CompletedProcess([], 0, "", "")
        else:
            cmd = ["systemctl", *args]
        proc = subprocess.run(cmd, text=True, capture_output=True)
        if check and proc.returncode != 0:
            raise MigrationError(f"{'systemctl ' + ' '.join(args)} failed: {proc.stderr.strip()}")
        return proc

    def probes_services(self) -> bool:
        """True when `systemctl` is a real probe, not the VM no-op.

        Same precedence as `systemctl()`: a `SCOURGE_SYSTEMCTL` stub answers
        even when systemd is switched off for the VM, so an inherited
        `SCOURGE_NO_SYSTEMD` must not silently silence a verification step.
        """
        return (bool(os.environ.get("SCOURGE_SYSTEMCTL"))
                or not os.environ.get("SCOURGE_NO_SYSTEMD"))

    def manager_run(self, args: list[str]) -> str:
        proc = subprocess.run([str(self.manager), *args], text=True,
                              capture_output=True, env=os.environ.copy())
        if proc.returncode != 0:
            raise MigrationError(
                f"manager {' '.join(args)} failed:\n{proc.stdout}\n{proc.stderr}")
        return proc.stdout

    def plan(self, bundle: Path) -> dict:
        args = ["plan", str(bundle), "--json"]
        if self.unsigned:
            args.append("--allow-unsigned")
        return json.loads(self.manager_run(args))

    def apply_bundle(self, bundle: Path, plan: dict | None = None) -> dict:
        plan = plan or self.plan(bundle)
        args = ["apply", str(bundle), "--approve", "--confirm-h1"]
        if self.unsigned:
            args.append("--allow-unsigned")
        for warning in plan.get("warnings", []):
            if warning.get("accept_required"):
                # A warning with a stable code is accepted by that code; the
                # generated ID stays the acceptance for code-less warnings.
                args += ["--accept-warning", warning.get("code") or warning["id"]]
        self.manager_run(args)
        return plan

    def installed_ids(self) -> list[str]:
        return [entry["id"] for entry in json.loads(self.manager_run(["list", "--json"]))]

    def declared_units(self, package_id: str) -> list[str]:
        status = json.loads(self.manager_run(["status", package_id, "--json"]))
        installed = status.get("installed") or {}
        return [unit for unit in installed.get("services", []) if unit]

    def stop_unit(self, unit: str) -> None:
        stop = self.systemctl("stop", unit)
        if stop.returncode != 0:
            raise MigrationError(
                f"could not stop {unit}: {stop.stderr.strip()}")
        active = self.systemctl("is-active", "--quiet", unit)
        if active.returncode == 0:
            raise MigrationError(f"{unit} is still active after stop")

    def stop_declared_units(self, package_id: str) -> None:
        for unit in self.declared_units(package_id):
            self.stop_unit(unit)

    # ---- preflight -------------------------------------------------------
    def preflight(self) -> dict:
        if self.marker.exists():
            raise MigrationError(f"split marker already exists: {self.marker}")
        if not (self.root / "legacy_catalog.json").is_file():
            raise MigrationError(
                f"legacy catalog missing at {self.root / 'legacy_catalog.json'}")
        if not self.oem_layout.is_file():
            raise MigrationError(f"OEM layout capture missing: {self.oem_layout}")
        if not self.stock_backup.is_dir():
            raise MigrationError(f"stock backup chain missing: {self.stock_backup}")
        if not self.config.is_file():
            raise MigrationError(f"legacy config missing: {self.config}")
        for entry in self.spec.get("retire", []):
            target = target_path(self.fs_root, entry["path"])
            if "restore" in entry:
                source = self.stock_backup / entry["restore"]
                if not source.is_file():
                    if entry.get("optional"):
                        continue
                    raise MigrationError(f"stock backup missing: {source}")
                expected = entry.get("sha256")
                if not expected:
                    raise MigrationError(f"stock backup restore needs sha256: {source}")
                if sha256(source) != expected:
                    raise MigrationError(f"stock backup hash mismatch: {source}")
            if target.exists() and "remove" not in entry and "restore" not in entry:
                raise MigrationError(f"retire entry has no action: {target}")
        bundle_ids = {package_id for package_id, _ in self.bundles}
        for required in self.spec.get("required_ids", []):
            if required not in bundle_ids:
                raise MigrationError(f"required package missing from spec bundles: {required}")
        if self.spec.get("adopt_package") in self.installed_ids():
            raise MigrationError("adopted package already has a receipt")
        for package_id, bundle in self.bundles:
            if not bundle.is_dir():
                raise MigrationError(f"split bundle missing for {package_id}: {bundle}")
            if package_id in self.installed_ids():
                raise MigrationError(f"split package already installed: {package_id}")
        dry = json.loads(self.manager_run(
            ["adopt", self.spec["legacy_id"], "--json"]))
        if dry.get("status") != "verified":
            raise MigrationError(f"legacy adoption did not verify: {dry}")
        # Only dependency-free bundles can be planned before the staged
        # install. Dependent plans are built in order during apply.
        plans = []
        for package_id, bundle in self.bundles:
            manifest = json.loads((bundle / "manifest.json").read_text())
            if manifest.get("relations", {}).get("requires"):
                continue
            plan = self.plan(bundle)
            plans.append({
                "id": package_id,
                "plan_id": plan.get("plan_id"),
                "warnings": [w.get("id") for w in plan.get("warnings", [])
                             if w.get("accept_required")],
            })
        return {"status": "verified", "legacy": dry, "plans": plans}

    # ---- snapshot --------------------------------------------------------
    def snapshot(self) -> tuple[Path, dict]:
        txn = f"tweaks-split-{int(time.time())}-{os.getpid()}"
        snapshot = self.root / "backups" / "tweaks-split" / txn
        files = snapshot / "files"
        files.mkdir(parents=True, exist_ok=False)
        copied = []
        for entry in self.spec.get("retire", []):
            source = target_path(self.fs_root, entry["path"])
            if source.exists():
                rel = entry["path"].lstrip("/")
                dest = files / rel
                dest.parent.mkdir(parents=True, exist_ok=True)
                if source.is_dir():
                    copytree_meta(source, dest)
                else:
                    copy_meta(source, dest)
                copied.append(entry["path"])
        if self.config.exists():
            cfg_dest = snapshot / "config.conf"
            copy_meta(self.config, cfg_dest)
        legacy_enabled = self.systemctl("is-enabled", "--quiet", self.legacy_service).returncode == 0
        legacy_active = self.systemctl("is-active", "--quiet", self.legacy_service).returncode == 0
        journal = {
            "schema": 1,
            "txn": txn,
            "snapshot": str(snapshot),
            "files": copied,
            "config": str(self.config),
            "marker": str(self.marker),
            "legacy_service": self.legacy_service,
            "legacy_enabled": legacy_enabled,
            "legacy_active": legacy_active,
            "bundles": [{"id": p, "path": str(b)} for p, b in self.bundles],
            "status": "snapshotted",
            "created": int(time.time()),
        }
        write_json(snapshot / "journal.json", journal)
        return snapshot, journal

    # ---- apply -----------------------------------------------------------
    def migrate(self) -> dict:
        preflight = self.preflight()
        if not self.approve:
            return {**preflight, "status": "dry-run"}
        snapshot, journal = self.snapshot()
        result: dict[str, Any] = {
            "status": "migrating",
            "txn": journal["txn"],
            "snapshot": str(snapshot),
            "plans": preflight["plans"],
            "adopted": None,
        }
        try:
            adopted = json.loads(self.manager_run(
                ["adopt", self.spec["legacy_id"], "--approve", "--json"]))
            result["adopted"] = adopted.get("package")
            self.systemctl("disable", self.legacy_service, check=True)
            self.systemctl("stop", self.legacy_service, check=True)
            journal["adopted"] = adopted
            journal["status"] = "adopted"
            write_json(snapshot / "journal.json", journal)

            for package_id, bundle in self.bundles:
                plan = self.apply_bundle(bundle)
                result.setdefault("applied", []).append({
                    "id": package_id,
                    "plan_id": plan.get("plan_id"),
                })
                journal.setdefault("applied", []).append({
                    "id": package_id,
                    "plan_id": plan.get("plan_id"),
                })
                write_json(snapshot / "journal.json", journal)

            self.retire()
            self.migrate_config()
            layout = self.publish_layout()
            if not self.verify_layout(layout):
                raise MigrationError("layout does not contain exactly one Tweaks and one Reboot tile")
            marker = {
                "schema": 1,
                "txn": journal["txn"],
                "legacy_id": self.spec["legacy_id"],
                "adopted_package": result["adopted"],
                "bundles": [p for p, _ in self.bundles],
                "snapshot": str(snapshot),
                "created": int(time.time()),
            }
            write_json(self.marker, marker)
            self.verify()
            journal["status"] = "complete"
            journal["marker"] = str(self.marker)
            journal["layout"] = layout
            write_json(snapshot / "journal.json", journal)
            result["status"] = "complete"
            result["marker"] = str(self.marker)
            result["layout"] = layout
            return result
        except Exception:
            journal["status"] = "failed"
            write_json(snapshot / "journal.json", journal)
            raise

    def retire(self) -> None:
        for entry in self.spec.get("retire", []):
            target = target_path(self.fs_root, entry["path"])
            if "restore" in entry:
                source = self.stock_backup / entry["restore"]
                if not source.is_file():
                    if entry.get("optional"):
                        continue
                    raise MigrationError(f"stock backup missing: {source}")
                expected = entry.get("sha256")
                if not expected:
                    raise MigrationError(f"stock backup restore needs sha256: {source}")
                if sha256(source) != expected:
                    raise MigrationError(f"stock backup hash mismatch: {source}")
                target.parent.mkdir(parents=True, exist_ok=True)
                copy_meta(source, target)
            elif "remove" in entry:
                if target.is_dir():
                    shutil.rmtree(target)
                else:
                    target.unlink(missing_ok=True)
        if self.legacy_service:
            self.systemctl("disable", self.legacy_service)
        # Ota/blue-light state stays in /rw_data/tweaks; it is not removed.

    def migrate_config(self) -> None:
        if not self.config.exists():
            raise MigrationError(f"config missing: {self.config}")
        lines = self.config.read_text().splitlines()
        found = False
        out = []
        for line in lines:
            if line.startswith("config_version="):
                out.append("config_version=3")
                found = True
            else:
                out.append(line)
        if not found:
            out.append("config_version=3")
        self.config.write_text("\n".join(out) + "\n")

    def publish_layout(self) -> dict:
        args = ["layout", "--rebuild", "--json"]
        return json.loads(self.manager_run(args))

    def verify_layout(self, layout: dict) -> bool:
        ids = [tile.get("tile_id") for tile in layout.get("tiles", [])]
        ids += [tile.get("tile_id") for tile in layout.get("all_apps", [])]
        return ids.count("tweaks") == 1 and ids.count("reboot") == 1

    def verify(self) -> None:
        ids = self.installed_ids()
        for package_id, _ in self.bundles:
            if package_id not in ids:
                raise MigrationError(f"split package missing after migration: {package_id}")
        text = self.config.read_text() if self.config.exists() else ""
        if "config_version=3" not in text:
            raise MigrationError("config_version=3 was not written")
        if self.legacy_service and self.probes_services():
            if self.systemctl("is-active", "--quiet", self.legacy_service).returncode == 0:
                raise MigrationError("legacy service is still active")
        if not self.marker.is_file():
            raise MigrationError("split marker was not written")

    # ---- rollback --------------------------------------------------------
    def latest_journal(self) -> Path:
        base = self.root / "backups" / "tweaks-split"
        journals = sorted(base.glob("*/journal.json"), key=lambda p: p.stat().st_mtime)
        if not journals:
            raise MigrationError(f"no migration journal under {base}")
        return journals[-1]

    def rollback(self) -> dict:
        journal_path = self.latest_journal()
        journal = load_json(journal_path)
        snapshot = Path(journal["snapshot"])
        marker = Path(journal.get("marker", self.marker))
        result = {"status": "rolling-back", "snapshot": str(snapshot)}
        try:
            installed = set(self.installed_ids())
            journal_bundles = journal.get("bundles", [])
            for entry in reversed(journal_bundles):
                package_id = entry.get("id", "")
                if package_id and package_id in installed:
                    # The manager refuses a running declared unit; stop and
                    # confirm each split unit before asking it to remove.
                    self.stop_declared_units(package_id)
                    self.manager_run(["remove", package_id, "--approve"])
                    installed.discard(package_id)
            installed = set(self.installed_ids())
            adopted = journal.get("adopted", {})
            adopted_package = adopted.get("package") if isinstance(adopted, dict) else None
            if adopted_package and adopted_package in installed:
                self.stop_declared_units(adopted_package)
                self.manager_run(["remove", adopted_package, "--approve"])
            for rel in journal.get("files", []):
                source = snapshot / "files" / rel.lstrip("/")
                target = target_path(self.fs_root, rel)
                if not source.exists():
                    raise MigrationError(f"migration snapshot is missing {source}")
                if source.is_dir():
                    if target.exists():
                        shutil.rmtree(target)
                    copytree_meta(source, target)
                elif source.is_file():
                    target.parent.mkdir(parents=True, exist_ok=True)
                    copy_meta(source, target)
            cfg_backup = snapshot / "config.conf"
            if cfg_backup.is_file():
                self.config.parent.mkdir(parents=True, exist_ok=True)
                copy_meta(cfg_backup, self.config)
            if journal.get("legacy_enabled"):
                proc = self.systemctl("enable", journal.get("legacy_service", ""))
                if proc.returncode != 0:
                    raise MigrationError("could not re-enable the legacy service")
            if journal.get("legacy_active"):
                proc = self.systemctl("start", journal.get("legacy_service", ""))
                if proc.returncode != 0:
                    raise MigrationError("could not restart the legacy service")
            marker.unlink(missing_ok=True)
            (marker.parent / (marker.name + ".rollback-incomplete")).unlink(missing_ok=True)
            journal["status"] = "rolled-back"
            write_json(journal_path, journal)
            result["status"] = "rolled-back"
            return result
        except Exception as error:
            incomplete = marker.parent / (marker.name + ".rollback-incomplete")
            write_json(incomplete, {"error": str(error), "journal": str(journal_path)})
            journal["status"] = "rollback-incomplete"
            journal["rollback_error"] = str(error)
            write_json(journal_path, journal)
            raise


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--spec", type=Path, required=True)
    parser.add_argument("--manager", default=None,
                        help="path to scourge-pkg (default: SCOURGE_MANAGER_BIN)")
    parser.add_argument("--approve", action="store_true")
    parser.add_argument("--rollback", action="store_true")
    parser.add_argument("--allow-unsigned", action="store_true")
    parser.add_argument("--json", action="store_true")
    args = parser.parse_args()
    if args.manager:
        os.environ["SCOURGE_MANAGER_BIN"] = args.manager
    try:
        migration = Migration(args.spec, approve=args.approve,
                              rollback=args.rollback, unsigned=args.allow_unsigned,
                              json_output=args.json)
        if args.rollback:
            result = migration.rollback()
        else:
            result = migration.migrate()
        if args.json:
            print(json.dumps(result, indent=2))
        elif result.get("status") == "dry-run":
            print("dry-run verified")
            for plan in result.get("plans", []):
                print(f"  {plan['id']}: {plan.get('plan_id')}")
        else:
            print(f"{result.get('status')}: {result.get('marker', result.get('snapshot', ''))}")
        return 0
    except (MigrationError, json.JSONDecodeError, OSError, KeyError) as error:
        print(f"migration failed: {error}", file=sys.stderr)
        return 1


if __name__ == "__main__":
    raise SystemExit(main())
