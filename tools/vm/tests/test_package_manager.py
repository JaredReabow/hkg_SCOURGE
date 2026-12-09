# SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
# SPDX-License-Identifier: AGPL-3.0-only

"""Phase 6 package-manager scenarios, runnable without OEM material.

Every case uses disposable ``/tmp`` fixtures and synthetic bundles. The real
manager binary is exercised; nothing here patches a stock file, loads a vendor
image or claims car validation. Cases that need a component this manager build
does not implement are reported as explicit skips, never as passes.
"""
from __future__ import annotations

import json
import os
import shutil
import stat
import subprocess
import tempfile
import time
import unittest
from pathlib import Path

from harness.package_manager import (
    KEY_ID,
    REPO,
    BundleBuilder,
    FakeSystemctl,
    Fixture,
    ManagerServer,
    ManagerUnavailable,
    require_manager_binary,
    sha256,
)

TMP_ROOT = Path("/tmp/opencode") if Path("/tmp/opencode").is_dir() else None
TILE_QML = b"import QtQuick 2.0\nItem { }\n"
TILE_ICON = b"\x89PNG\r\n\x1a\nscourge-fixture"
OEM_OCCUPIED = [
    (page, cell)
    for page in (1, 2)
    for cell in range(7)
] + [(3, cell) for cell in range(4)]


def write_file(path: Path, data: bytes, mode: int = 0o644) -> None:
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_bytes(data)
    path.chmod(mode)


def add_adapter_tile(builder: BundleBuilder, tile_id: str, order: int) -> None:
    """Install the three package-owned QML files a tile descriptor needs."""
    package_id = builder.package_id
    tile = builder.add_file(
        "Tile.qml",
        f"/app/share/AppHomeScreen/qml_eco3.0/component/"
        f"scourge-packages/{package_id}/Tile.qml",
        TILE_QML,
    )
    page = builder.add_file(
        "Page.qml",
        f"/app/share/AppHomeScreen/qml_eco3.0/HomeScreen/"
        f"scourge-packages/{package_id}/Page.qml",
        TILE_QML,
    )
    icon = builder.add_file(
        "icon.png",
        f"/app/share/AppHomeScreen/qml_eco3.0/component/"
        f"scourge-packages/{package_id}/assets/icon.png",
        TILE_ICON,
    )
    builder.add_tile(
        tile_id,
        order=order,
        display_name=package_id,
        tile_qml=tile["destination"],
        page_qml=page["destination"],
        icon=icon["destination"],
    )


def contribution_bundle(root: Path, package_id: str,
                        controls: list[dict]) -> Path:
    """Build a system-scope mod package with tweaks controls and a unit."""
    service = package_id
    unit = f"{service}.service"
    builder = BundleBuilder(root, package_id, class_="mod", scope="system")
    builder.add_file(
        "unit",
        f"/etc/systemd/system/{unit}",
        f"[Unit]\nDescription={service} fixture\n".encode(),
        mode=0o644,
    )
    builder.add_service(unit, enable=False)
    for control in controls:
        control.setdefault("apply", {"kind": "http", "service": service})
    builder.add_contribution({
        "contract": "ui.contributions@1",
        "schema": 1,
        "host": "tweaks",
        "host_abi": "ui.host.tweaks@1",
        "package": package_id,
        "type": "control",
        "controls": controls,
    })
    return builder.build()


def write_pending_transaction(fixture: Fixture, *,
                              name: str = "demo-1-1",
                              destination: str = "/etc/recover.conf",
                              current: bytes = b"new",
                              backup: bytes | None = b"old",
                              status: str = "applied") -> tuple[Path, Path]:
    """Create the on-disk shape a killed transaction leaves behind."""
    target = fixture.destination(destination)
    write_file(target, current)
    backup_path = fixture.state / "backups" / "demo" / "txn" / "000-recover.conf"
    if backup is not None:
        write_file(backup_path, backup)
    txn = fixture.state / "state" / "transactions" / name
    txn.mkdir(parents=True, exist_ok=True)
    (txn / "pending").write_text("pending\n")
    step = {
        "seq": 1,
        "destination": destination,
        "backup": str(backup_path),
        "prior_sha": sha256(backup) if backup is not None else None,
        "installed_sha": sha256(current),
        "created": False,
        "status": status,
    }
    (txn / "journal.jsonl").write_text(json.dumps(step) + "\n")
    return txn, backup_path


def legacy_catalog_package(service: str = "") -> dict:
    """One schema-2 legacy package with a complete captured set.

    Synthetic bytes only: the set pins the fixture file exactly and names an
    owner asset for provenance. Schema 1 per-file hash lists are deliberately
    absent; the manager rejects that shape rather than upgrading it.
    """
    payload = b"legacy"
    return {
        "legacy_id": "legacy",
        "package": "legacy-app",
        "version": "1.0.0",
        "lineage": "scourge.legacy-app",
        "display_name": "Legacy",
        "inventory_path": "/rw_data/legacy",
        "service": service,
        "service_probe": None,
        "sets": [{
            "set_id": "legacy-1.0.0",
            "set_source": "owner-asset:" + sha256(b"legacy owner asset"),
            "capture_status": "captured",
            "files": [{
                "path": "/rw_data/legacy/bin",
                "sha256": sha256(payload),
                "size": len(payload),
                "mode": 0o644,
            }],
            "external_files": [],
            "owner_links": [],
            "owner_data": ["/rw_data/legacy/config"],
            "accounts": [],
        }],
        "host_variants": [],
        "restore_source": "/media/legacy-restore.bin",
        "migration": {},
        "provides": [],
    }


class PackageManagerTest(unittest.TestCase):
    @classmethod
    def setUpClass(cls) -> None:
        try:
            require_manager_binary()
        except ManagerUnavailable as error:
            raise unittest.SkipTest(str(error)) from error

    def setUp(self) -> None:
        self._tmp = tempfile.TemporaryDirectory(
            prefix="vm-package-manager-", dir=TMP_ROOT)
        self.root = Path(self._tmp.name)

    def tearDown(self) -> None:
        self._tmp.cleanup()

    def fixture(self, name: str = "fixture",
                systemctl: FakeSystemctl | None = None) -> Fixture:
        return Fixture(self.root / name, systemctl=systemctl)

    def assert_no_mutation(self, fixture: Fixture, target: Path,
                           prior: bytes | None = None) -> None:
        if prior is None:
            self.assertFalse(target.exists(), f"{target} must not be created")
        else:
            self.assertTrue(target.exists(), f"{target} disappeared")
            self.assertEqual(target.read_bytes(), prior)
        self.assertEqual(fixture.transactions(), [])
        self.assertIsNone(fixture.installed("pkg-fixture"))
        self.assertEqual(fixture.jobs(), [])


class BundleTransactionTests(PackageManagerTest):
    def test_signed_and_unsigned_install_receipt_noop_remove_restore(self) -> None:
        fixture = self.fixture()
        fixture.parked()

        signed_destination = "/rw_data/pkg-signed/prior.conf"
        signed_target = fixture.destination(signed_destination)
        signed_stock = b"signed prior bytes\n"
        write_file(signed_target, signed_stock, 0o640)
        signed = BundleBuilder(self.root / "bundle-signed", "pkg-signed")
        signed.add_file(
            "config.conf",
            signed_destination,
            b"signed package bytes\n",
            mode=0o600,
            prior={"kind": "sha256", "value": sha256(signed_stock)},
        )
        signed_bundle = signed.build()
        fixture.sign(signed_bundle)

        plan = fixture.plan(signed_bundle)
        self.assertEqual(plan["trust"], f"signed:{KEY_ID}")
        self.assertEqual(fixture.hard_warnings(plan), [])
        self.assertEqual(len(plan["files"]), 1)
        self.assertEqual(plan["files"][0]["destination"], signed_destination)
        fixture.apply(signed_bundle, plan=plan)

        receipt = fixture.last_receipt()
        self.assertEqual(receipt["status"], "ok")
        self.assertEqual(receipt["action"], "apply")
        self.assertEqual(receipt["changed"], [signed_destination])
        installed = fixture.installed("pkg-signed")
        self.assertIsNotNone(installed)
        record = installed["files"][0]
        self.assertEqual(record["sha256"], sha256(b"signed package bytes\n"))
        self.assertEqual(record["prior_sha256"], sha256(signed_stock))
        self.assertTrue(Path(record["backup"]).is_file())
        status = fixture.status("pkg-signed")
        self.assertEqual(status["verify"], [])
        self.assertEqual(status["installed"]["files"][0]["sha256"],
                         record["sha256"])

        before_mtime = signed_target.stat().st_mtime_ns
        repeat_plan = fixture.plan(signed_bundle)
        self.assertEqual(repeat_plan["files"], [])
        self.assertEqual(signed_target.stat().st_mtime_ns, before_mtime)

        unsigned_destination = "/rw_data/pkg-unsigned/prior.conf"
        unsigned_target = fixture.destination(unsigned_destination)
        unsigned_stock = b"unsigned prior bytes\n"
        write_file(unsigned_target, unsigned_stock, 0o604)
        unsigned = BundleBuilder(self.root / "bundle-unsigned", "pkg-unsigned")
        unsigned.add_file(
            "config.conf",
            unsigned_destination,
            b"unsigned package bytes\n",
            mode=0o600,
            prior={"kind": "sha256", "value": sha256(unsigned_stock)},
        )
        unsigned_bundle = unsigned.build()
        unsigned_plan = fixture.plan(unsigned_bundle, allow_unsigned=True)
        self.assertEqual(unsigned_plan["trust"], "unsigned")
        hard = fixture.hard_warnings(unsigned_plan)
        self.assertEqual(len(hard), 1)
        self.assertEqual(hard[0]["family"], "unsigned-bundle")
        self.assertTrue(hard[0]["h1"])
        fixture.apply(unsigned_bundle, allow_unsigned=True, plan=unsigned_plan)
        unsigned_receipt = fixture.last_receipt()
        self.assertEqual(unsigned_receipt["status"], "ok")
        self.assertEqual(unsigned_receipt["accepted_warning_ids"],
                         [hard[0]["id"]])
        # The paired record keeps the stable code next to the resolved ID.
        self.assertEqual(unsigned_receipt["accepted_warnings"],
                         [{"code": hard[0]["code"], "id": hard[0]["id"]}])
        self.assertEqual(fixture.installed("pkg-unsigned")["trust"], "unsigned")

        ids = [entry["id"] for entry in fixture.list()]
        self.assertEqual(ids, sorted(ids))
        self.assertIn("pkg-signed", ids)
        self.assertIn("pkg-unsigned", ids)
        self.assertIn("sigfree", ids)

        fixture.remove("pkg-unsigned")
        self.assertEqual(unsigned_target.read_bytes(), unsigned_stock)
        self.assertEqual(stat.S_IMODE(unsigned_target.stat().st_mode), 0o604)
        self.assertIsNone(fixture.installed("pkg-unsigned"))

        fixture.remove("pkg-signed")
        self.assertEqual(signed_target.read_bytes(), signed_stock)
        self.assertEqual(stat.S_IMODE(signed_target.stat().st_mode), 0o640)
        self.assertIsNone(fixture.installed("pkg-signed"))

    def test_repeat_apply_keeps_remove_backups(self) -> None:
        """A second no-op apply must preserve the receipt/backup remove needs.

        Regression for the Phase 1B manager defect: the installed receipt is
        not replaced with an empty mutation list on an idempotent re-apply, so
        a later remove still restores the original bytes and mode.
        """
        fixture = self.fixture("repeat")
        fixture.parked()
        destination = "/rw_data/pkg-repeat/prior.conf"
        target = fixture.destination(destination)
        prior = b"repeat prior bytes\n"
        write_file(target, prior, 0o640)
        builder = BundleBuilder(self.root / "bundle-repeat", "pkg-repeat")
        builder.add_file(
            "f", destination, b"repeat package bytes\n", mode=0o600,
            prior={"kind": "sha256", "value": sha256(prior)})
        bundle = builder.build()
        fixture.sign(bundle)
        fixture.apply(bundle)
        fixture.apply(bundle)
        fixture.remove("pkg-repeat")
        self.assertEqual(target.read_bytes(), prior)


class ReplacesTests(PackageManagerTest):
    def test_remove_refuses_a_running_declared_unit_and_keeps_state(self) -> None:
        systemctl = FakeSystemctl(self.root / "remove-running-systemctl")
        fixture = self.fixture("remove-running", systemctl=systemctl)
        fixture.parked()
        bundle = contribution_bundle(
            self.root / "bundle-remove", "remove-demo",
            [{"id": "remove.control", "kind": "toggle", "title": "Remove",
              "order": 10, "default": False}])
        fixture.sign(bundle)
        fixture.apply(bundle)

        systemctl.set_state(active=True)
        state = fixture.state / "state" / "service" / "remove-demo.json"
        state.parent.mkdir(parents=True, exist_ok=True)
        state.write_text("{}")

        refused = fixture.remove("remove-demo", expect_ok=False)
        self.assertIn("unit_running", refused.stderr)
        self.assertIsNotNone(fixture.installed("remove-demo"))
        self.assertTrue(state.exists(), "the service record was deleted")

        systemctl.set_state(active=False)
        fixture.remove("remove-demo")
        self.assertIsNone(fixture.installed("remove-demo"))
        self.assertFalse(state.exists(), "the service record survived removal")

    def test_replaces_then_remove_restores_receipt_and_layered_file(self) -> None:
        fixture = self.fixture("replaces")
        fixture.parked()
        fixture.write_oem_layout([])
        destination = "/rw_data/old/file"
        target = fixture.destination(destination)
        stock = b"stock bytes\n"
        write_file(target, stock, 0o640)

        old = BundleBuilder(self.root / "bundle-old", "old")
        old.add_file(
            "f", destination, b"old package bytes\n", mode=0o600,
            prior={"kind": "sha256", "value": sha256(stock)})
        old_bundle = old.build()
        fixture.sign(old_bundle)
        fixture.apply(old_bundle)
        self.assertEqual(target.read_bytes(), b"old package bytes\n")
        self.assertEqual(stat.S_IMODE(target.stat().st_mode), 0o600)

        new_destination = "/rw_data/new/file"
        new = BundleBuilder(self.root / "bundle-new", "new")
        new.add_file("g", new_destination, b"new package bytes\n")
        new.add_relations(replaces=[{"id": "old", "range": ">=1.0.0"}])
        new_bundle = new.build()
        fixture.sign(new_bundle)
        plan = fixture.plan(new_bundle)
        self.assertTrue(any(
            warning["family"] == "replaces-installed"
            for warning in fixture.hard_warnings(plan)))
        fixture.apply(new_bundle, plan=plan)

        self.assertIsNone(fixture.installed("old"))
        installed_new = fixture.installed("new")
        self.assertIsNotNone(installed_new)
        self.assertEqual(
            [receipt["id"] for receipt in installed_new["replaced_receipts"]],
            ["old"])
        self.assertEqual(target.read_bytes(), stock)
        self.assertEqual(stat.S_IMODE(target.stat().st_mode), 0o640)
        self.assertEqual(fixture.destination(new_destination).read_bytes(),
                         b"new package bytes\n")

        fixture.remove("new")
        self.assertIsNone(fixture.installed("new"))
        restored_old = fixture.installed("old")
        self.assertIsNotNone(restored_old)
        self.assertEqual(target.read_bytes(), b"old package bytes\n")
        self.assertEqual(stat.S_IMODE(target.stat().st_mode), 0o600)
        self.assertFalse(fixture.destination(new_destination).exists())

        fixture.remove("old")
        self.assertIsNone(fixture.installed("old"))
        self.assertEqual(target.read_bytes(), stock)
        self.assertEqual(stat.S_IMODE(target.stat().st_mode), 0o640)


class AdoptionTests(PackageManagerTest):
    def legacy_catalog(self, service: str = "") -> list[dict]:
        return [legacy_catalog_package(service)]

    def prepare(self, fixture: Fixture, service: str = "") -> Path:
        inventory = fixture.fs / "rw_data" / "legacy"
        write_file(inventory / "bin", b"legacy")
        write_file(inventory / "config" / "keep", b"owner")
        fixture.write_legacy_catalog(self.legacy_catalog(service))
        return inventory

    def test_adoption_stops_and_restores_active_legacy_service(self) -> None:
        systemctl = FakeSystemctl(self.root / "systemctl")
        systemctl.set_state(enabled=True, active=True)
        fixture = self.fixture("adopt-service", systemctl=systemctl)
        fixture.parked()
        inventory = self.prepare(fixture, "legacy.service")

        dry = fixture.run("adopt", "legacy", "--json")
        self.assertEqual(dry.returncode, 0, dry.stderr)
        dry_result = json.loads(dry.stdout)
        self.assertTrue(dry_result["service_active"])
        self.assertTrue(dry_result["service_enabled"])
        self.assertEqual(dry_result["set_id"], "legacy-1.0.0")
        self.assertTrue(systemctl.active.exists())
        self.assertIsNone(fixture.installed("legacy-app"))

        adopted = fixture.run("adopt", "legacy", "--approve", "--json")
        self.assertEqual(adopted.returncode, 0, adopted.stderr)
        adopted_result = json.loads(adopted.stdout)
        self.assertTrue(adopted_result["service_stopped"])
        self.assertTrue(adopted_result["service_enabled"])
        # Adoption stops the active unit but does not disable it.
        self.assertFalse(systemctl.active.exists())
        self.assertTrue(systemctl.enabled.exists())
        receipt = fixture.installed("legacy-app")
        self.assertTrue(receipt["legacy_service_active"])
        self.assertTrue(receipt["legacy_service_enabled"])
        self.assertEqual(receipt["legacy_service"], "legacy.service")
        self.assertEqual((inventory / "bin").read_bytes(), b"legacy")

        # Adoption stops the unit but leaves it enabled, and the captured
        # enabled state is what removal restores; drift the live state away
        # from that capture so the restore is observable.
        systemctl.enabled.unlink()
        systemctl.log.write_text("")
        fixture.remove("legacy-app")
        self.assertIsNone(fixture.installed("legacy-app"))
        self.assertTrue(systemctl.active.exists())
        self.assertTrue(systemctl.enabled.exists())
        calls = systemctl.calls()
        self.assertIn("start legacy.service", calls)
        self.assertIn("enable legacy.service", calls)
        self.assertEqual((inventory / "bin").read_bytes(), b"legacy")
        self.assertEqual((inventory / "config" / "keep").read_bytes(), b"owner")

        # The other direction: captured inactive+disabled, drifted to active+
        # enabled, must be stopped and disabled again on removal.
        systemctl.set_state(enabled=False, active=False)
        adopted = fixture.run("adopt", "legacy", "--approve", "--json")
        self.assertEqual(adopted.returncode, 0, adopted.stderr)
        receipt = fixture.installed("legacy-app")
        self.assertFalse(receipt["legacy_service_active"])
        self.assertFalse(receipt["legacy_service_enabled"])
        systemctl.set_state(enabled=True, active=True)
        systemctl.log.write_text("")
        fixture.remove("legacy-app")
        self.assertIsNone(fixture.installed("legacy-app"))
        self.assertFalse(systemctl.active.exists())
        self.assertFalse(systemctl.enabled.exists())
        calls = systemctl.calls()
        self.assertIn("stop legacy.service", calls)
        self.assertIn("disable legacy.service", calls)

    def test_adoption_snapshot_loss_or_tamper_fails_closed(self) -> None:
        for variant in ("missing", "modified"):
            with self.subTest(variant=variant):
                fixture = self.fixture(f"adopt-{variant}")
                fixture.parked()
                inventory = self.prepare(fixture)
                adopted = fixture.run("adopt", "legacy", "--approve", "--json")
                self.assertEqual(adopted.returncode, 0, adopted.stderr)
                receipt = fixture.installed("legacy-app")
                snapshot = Path(receipt["adoption_backup"])
                if variant == "missing":
                    shutil.rmtree(snapshot)
                    expected = "adoption snapshot"
                else:
                    Path(receipt["files"][0]["backup"]).write_bytes(b"tampered")
                    expected = "modified"

                refused = fixture.remove("legacy-app", expect_ok=False)
                self.assertIn(expected, refused.stderr)
                self.assertIsNotNone(fixture.installed("legacy-app"))
                self.assertEqual((inventory / "bin").read_bytes(), b"legacy")


class ParkGateTests(PackageManagerTest):
    UNPARKED = (
        ("driving", {"gear": "D", "known": True, "age_ms": 0}),
        ("unknown", {"gear": "P", "known": False, "age_ms": 0}),
        ("malformed", "{not json"),
        ("stale", {"gear": "P", "known": True, "age_ms": 60000}),
        ("missing", None),
    )

    def signed_bundle(self, fixture: Fixture) -> Path:
        builder = BundleBuilder(self.root / f"bundle-{fixture.root.name}",
                                "pkg-fixture")
        builder.add_file("f", "/rw_data/pkg-fixture/new.conf", b"new bytes\n")
        bundle = builder.build()
        fixture.sign(bundle)
        return bundle

    def test_apply_refuses_unparked_states_and_parked_applies(self) -> None:
        fixture = self.fixture("apply")
        bundle = self.signed_bundle(fixture)
        target = fixture.destination("/rw_data/pkg-fixture/new.conf")
        for label, state in self.UNPARKED:
            with self.subTest(state=label):
                fixture.write_vehicle(state)
                result = fixture.apply(bundle, expect_ok=False)
                self.assertIn("not parked", result.stderr.lower())
                self.assert_no_mutation(fixture, target)

        fixture.parked()
        fixture.apply(bundle)
        self.assertEqual(target.read_bytes(), b"new bytes\n")
        self.assertEqual(fixture.last_receipt()["status"], "ok")

    def test_apply_detached_refuses_unparked_states(self) -> None:
        fixture = self.fixture("detached")
        bundle = self.signed_bundle(fixture)
        target = fixture.destination("/rw_data/pkg-fixture/new.conf")
        for label, state in self.UNPARKED:
            with self.subTest(state=label):
                fixture.write_vehicle(state)
                result = fixture.apply_detached(bundle, expect_ok=False)
                self.assertIn("not parked", result.stderr.lower())
                self.assertFalse(target.exists())
                self.assertEqual(fixture.jobs(), [])

        fixture.parked()
        accepted = fixture.apply_detached(bundle)
        self.assertTrue(accepted.stdout.strip())
        jobs = fixture.jobs()
        self.assertEqual(len(jobs), 1)
        job = json.loads(jobs[0].read_text())
        self.assertEqual(job["status"], "pending")

    def test_jobs_api_refuses_every_unparked_state_with_not_parked(self) -> None:
        fixture = self.fixture("jobs-api")
        fixture.parked()
        bundle = self.signed_bundle(fixture)
        plan = fixture.plan(bundle)
        body = {
            "bundle": str(bundle),
            "plan_id": plan["plan_id"],
            "consent_fp": plan["consent_fp"],
            "accepted_warning_ids": [],
            "confirm_h1": False,
            "allow_unsigned": False,
        }
        target = fixture.destination("/rw_data/pkg-fixture/new.conf")
        with ManagerServer(fixture) as server:
            for label, state in self.UNPARKED:
                with self.subTest(state=label):
                    fixture.write_vehicle(state)
                    status, payload = server.request("POST", "/jobs", body)
                    self.assertEqual(status, 403)
                    self.assertEqual(payload["error"], "not_parked")
                    apply_status, apply_payload = server.request("POST", "/apply", {
                        "bundle": str(bundle),
                        "approve": True,
                        "allow_unsigned": False,
                    })
                    self.assertEqual(apply_status, 403)
                    self.assertEqual(apply_payload["error"], "not_parked")
                    self.assertFalse(target.exists())
                    self.assertEqual(fixture.transactions(), [])
                    self.assertEqual(fixture.jobs(), [])

            fixture.parked()
            status, payload = server.request("POST", "/jobs", body)
            self.assertEqual(status, 202, payload)
            self.assertEqual(payload["job"]["status"], "pending")


class PlanConsentTests(PackageManagerTest):
    def unsigned_bundle(self, fixture: Fixture) -> Path:
        builder = BundleBuilder(self.root / f"bundle-{fixture.root.name}",
                                "pkg-fixture")
        builder.add_file("f", "/rw_data/pkg-fixture/new.conf", b"new bytes\n")
        bundle = builder.build()
        return bundle

    def test_jobs_api_stale_plan_and_missing_warning_write_nothing(self) -> None:
        fixture = self.fixture("consent-api")
        fixture.parked()
        bundle = self.unsigned_bundle(fixture)
        plan = fixture.plan(bundle, allow_unsigned=True)
        hard = fixture.hard_warnings(plan)
        self.assertEqual(len(hard), 1)
        target = fixture.destination("/rw_data/pkg-fixture/new.conf")
        base = {
            "bundle": str(bundle),
            "plan_id": plan["plan_id"],
            "allow_unsigned": True,
        }
        with ManagerServer(fixture) as server:
            status, payload = server.request("POST", "/jobs", {
                **base,
                "consent_fp": "00" * 32,
                "accept_warnings": [warning.get("code") or warning["id"]
                                    for warning in hard],
                "accepted_warning_ids": [warning["id"] for warning in hard],
                "confirm_h1": True,
            })
            self.assertEqual(status, 409, payload)
            self.assertEqual(payload["error"], "stale_plan")

            status, payload = server.request("POST", "/jobs", {
                **base,
                "consent_fp": plan["consent_fp"],
                "accepted_warning_ids": [],
                "confirm_h1": False,
            })
            self.assertEqual(status, 403, payload)
            self.assertIn("consent rejected", payload.get("error", ""))
            self.assertIn(hard[0]["id"], payload.get("error", ""))

            status, payload = server.request("POST", "/apply", {
                **base,
                "approve": True,
                "consent_fp": "11" * 32,
                "accept_warnings": [warning.get("code") or warning["id"]
                                    for warning in hard],
                "accepted_warning_ids": [warning["id"] for warning in hard],
                "confirm_h1": True,
            })
            self.assertEqual(status, 409, payload)
            self.assertEqual(payload["error"], "stale_plan")

            status, payload = server.request("POST", "/apply", {
                **base,
                "approve": True,
                "consent_fp": plan["consent_fp"],
                "accepted_warning_ids": [],
                "confirm_h1": False,
            })
            self.assertEqual(status, 400, payload)
            self.assertIn("consent rejected", payload.get("error", ""))

            self.assertFalse(target.exists())
            self.assertEqual(fixture.transactions(), [])
            self.assertEqual(fixture.jobs(), [])
            self.assertIsNone(fixture.installed("pkg-fixture"))

    def test_cli_stale_consent_and_missing_warning_write_nothing(self) -> None:
        fixture = self.fixture("consent-cli")
        fixture.parked()
        bundle = self.unsigned_bundle(fixture)
        target = fixture.destination("/rw_data/pkg-fixture/new.conf")

        stale = fixture.apply(
            bundle, allow_unsigned=True, accept_hard=False,
            consent_fp="00" * 32, expect_ok=False)
        self.assertIn("stale plan", stale.stderr.lower())
        self.assert_no_mutation(fixture, target)

        missing = fixture.apply(
            bundle, allow_unsigned=True, accept_hard=False, expect_ok=False)
        self.assertIn("must be accepted separately", missing.stderr)
        self.assert_no_mutation(fixture, target)


class RecoveryTests(PackageManagerTest):
    def test_recovery_missing_backup_fails_closed_and_blocks_apply(self) -> None:
        fixture = self.fixture("recover-missing")
        fixture.parked()
        txn, _ = write_pending_transaction(fixture, backup=None)
        target = fixture.destination("/etc/recover.conf")

        with ManagerServer(fixture) as server:
            status, health = server.request("GET", "/health")
            for _ in range(40):
                if health.get("recovery"):
                    break
                time.sleep(0.05)
                status, health = server.request("GET", "/health")
            self.assertEqual(status, 200)
            self.assertFalse(health["ok"])
            self.assertIn("demo-1-1", health["pending_transaction"])
            self.assertIn("recovery backup", health["recovery"])

        marker = fixture.state / "state" / "recovery.marker"
        self.assertTrue(marker.exists(), "failed recovery must leave a marker")
        recorded = json.loads(marker.read_text())
        self.assertIn("recovery backup", recorded["reason"])
        self.assertIn("demo-1-1", recorded["txn_id"])
        recover = fixture.run("recover", "--json")
        self.assertNotEqual(recover.returncode, 0)
        self.assertIn("recovery backup", recover.stderr)
        self.assertTrue((txn / "pending").exists())
        self.assertFalse((txn / "rolled-back").exists())
        self.assertEqual(target.read_bytes(), b"new")

        builder = BundleBuilder(self.root / "bundle-after", "pkg-after")
        builder.add_file("f", "/rw_data/pkg-after/file", b"blocked\n")
        bundle = builder.build()
        fixture.sign(bundle)
        blocked = fixture.apply(bundle, expect_ok=False)
        self.assertEqual(blocked.returncode, 18, blocked.stderr)
        self.assertIn("recovery-required", blocked.stderr)
        self.assertFalse(
            fixture.destination("/rw_data/pkg-after/file").exists())
        self.assertIsNone(fixture.installed("pkg-after"))

    def test_recovery_rolls_back_intent_with_valid_backup(self) -> None:
        fixture = self.fixture("recover-intent")
        txn, _ = write_pending_transaction(
            fixture, status="intent", backup=b"old")
        target = fixture.destination("/etc/recover.conf")

        recovered = fixture.run("recover", "--json")
        self.assertEqual(recovered.returncode, 0, recovered.stderr)
        # `recover --json` reports {"recovered": [...], "replay": {...}}.
        result = json.loads(recovered.stdout)
        self.assertEqual(len(result["recovered"]), 1)
        self.assertIn("rolled back", result["recovered"][0])
        self.assertEqual(target.read_bytes(), b"old")
        self.assertFalse((txn / "pending").exists())
        self.assertTrue((txn / "rolled-back").exists())


class ServicePolicyTests(PackageManagerTest):
    UNIT = "demo.service"
    UNIT_PATH = "/etc/systemd/system/demo.service"

    def service_bundle(self, version: str, start: str, data: bytes,
                       prior: dict) -> Path:
        builder = BundleBuilder(self.root / f"bundle-{version}", "pkg-fixture",
                                version=version)
        builder.add_file("demo.service", self.UNIT_PATH, data,
                         mode=0o644, prior=prior)
        builder.add_service(self.UNIT, enable=True, start=start)
        return builder.build()

    def test_try_failure_records_soft_warning_and_keeps_files(self) -> None:
        systemctl = FakeSystemctl(self.root / "systemctl")
        systemctl.set_state(enabled=False, active=False, fail_restart=True)
        fixture = self.fixture("try", systemctl=systemctl)
        fixture.parked()
        unit = b"[Unit]\nDescription=try fixture\n"
        bundle = self.service_bundle(
            "1.0.0", "try", unit, {"kind": "absent"})
        fixture.sign(bundle)
        fixture.apply(bundle)

        receipt = fixture.last_receipt()
        self.assertEqual(receipt["status"], "ok")
        self.assertEqual(receipt["rolled_back"], [])
        self.assertIn("service demo.service did not become active (start: try)",
                      receipt["soft_warnings"])
        self.assertIsNotNone(fixture.installed("pkg-fixture"))
        target = fixture.destination(self.UNIT_PATH)
        self.assertEqual(target.read_bytes(), unit)
        self.assertEqual(stat.S_IMODE(target.stat().st_mode), 0o644)
        self.assertIn("restart demo.service", systemctl.calls())

    def test_require_failure_rolls_back_and_restores_prior_service_state(self) -> None:
        systemctl = FakeSystemctl(self.root / "systemctl")
        systemctl.set_state(enabled=True, active=True, fail_restart=True)
        fixture = self.fixture("require", systemctl=systemctl)
        fixture.parked()
        prior_unit = b"[Unit]\nDescription=prior fixture\n"
        target = fixture.destination(self.UNIT_PATH)
        write_file(target, prior_unit, 0o640)
        replacement = b"[Unit]\nDescription=require fixture\n"
        bundle = self.service_bundle(
            "2.0.0", "require", replacement,
            {"kind": "sha256", "value": sha256(prior_unit)})
        fixture.sign(bundle)
        before_calls = len(systemctl.calls())

        result = fixture.apply(bundle, expect_ok=False)
        self.assertIn("start: require", result.stderr)

        receipt = fixture.last_receipt()
        self.assertEqual(receipt["status"], "failed")
        self.assertEqual(receipt["rolled_back"], [self.UNIT_PATH])
        self.assertIn("start: require", receipt["note"])
        self.assertEqual(target.read_bytes(), prior_unit)
        self.assertEqual(stat.S_IMODE(target.stat().st_mode), 0o640)
        self.assertIsNone(fixture.installed("pkg-fixture"))
        self.assertTrue(systemctl.enabled.exists())
        self.assertTrue(systemctl.active.exists())

        tail = systemctl.calls()[before_calls:]
        for expected in ("stop demo.service", "disable demo.service",
                         "enable demo.service", "start demo.service"):
            self.assertIn(expected, tail)
        disable_index = tail.index("disable demo.service")
        enable_index = max(index for index, call in enumerate(tail)
                           if call == "enable demo.service")
        start_index = tail.index("start demo.service")
        self.assertLess(disable_index, enable_index)
        self.assertLess(enable_index, start_index)


class ContributionRegistryTests(PackageManagerTest):
    def control(self, control_id: str, order: int, title: str,
                default: bool) -> dict:
        return {
            "id": control_id,
            "kind": "toggle",
            "title": title,
            "order": order,
            "default": default,
        }

    def install_contributions(self, fixture: Fixture,
                              package_id: str = "contrib",
                              controls: list[dict] | None = None) -> Path:
        fixture.parked()
        fixture.write_oem_layout([])
        bundle = contribution_bundle(
            self.root / f"bundle-{package_id}", package_id,
            controls or [self.control("tweak-one", 10, "Tweak one", True)])
        fixture.sign(bundle)
        plan = fixture.plan(bundle)
        self.assertTrue(any(
            warning["family"] == "package-ui"
            for warning in fixture.hard_warnings(plan)))
        fixture.apply(bundle, plan=plan)
        return bundle

    def test_ui_contributions_registry_output_is_canonical(self) -> None:
        fixture = self.fixture(
            "contrib-registry",
            systemctl=FakeSystemctl(self.root / "contrib-systemctl"),
        )
        self.install_contributions(fixture, controls=[
            self.control("tweak-late", 30, "Late", True),
            self.control("tweak-early", 10, "Early", False),
        ])
        before = fixture.layout(rebuild=True)
        revision = str(before["revision"])
        self.assertTrue(revision.isdigit())

        tweaks = json.loads(
            (fixture.state / "ui" / "registry" / "tweaks.json").read_text())
        self.assertEqual(tweaks["contract"], "ui.contributions@1")
        self.assertEqual(tweaks["schema"], 1)
        self.assertEqual(tweaks["host"], "tweaks")
        self.assertEqual(tweaks["state_revision"], revision)
        self.assertEqual(
            [entry["controls"][0]["id"] for entry in tweaks["descriptors"]],
            ["tweak-early", "tweak-late"])
        for entry in tweaks["descriptors"]:
            self.assertEqual(len(entry["controls"]), 1)
            self.assertEqual(entry["package"], "contrib")
            self.assertEqual(entry.get("contributions", []), [])
        self.assertEqual(
            tweaks["descriptors"][0]["controls"][0]["default"], False)
        self.assertEqual(
            tweaks["descriptors"][1]["controls"][0]["default"], True)

        network = json.loads(
            (fixture.state / "ui" / "registry" / "network.json").read_text())
        self.assertEqual(network["host"], "network")
        self.assertEqual(network["descriptors"], [])
        self.assertEqual(network["state_revision"], revision)

        fixture.remove("contrib")
        after = fixture.layout(rebuild=True)
        self.assertGreater(after["revision"], before["revision"])
        cleared = json.loads(
            (fixture.state / "ui" / "registry" / "tweaks.json").read_text())
        self.assertEqual(cleared["descriptors"], [])
        self.assertEqual(cleared["state_revision"], str(after["revision"]))

    def test_contribution_and_layout_api(self) -> None:
        fixture = self.fixture("contrib-api")
        self.install_contributions(fixture)
        revision = json.loads(
            (fixture.state / "ui" / "registry" / "tweaks.json").read_text()
        )["state_revision"]
        with ManagerServer(fixture) as server:
            status, revision_body = server.request("GET", "/layout/rev")
            self.assertEqual(status, 200)
            self.assertEqual(str(revision_body["revision"]), revision)

            status, layout, headers = server.request_full(
                "GET", "/layout/tiles")
            self.assertEqual(status, 200)
            self.assertEqual(layout["schema"], 1)
            self.assertEqual(layout["revision"], int(revision))
            self.assertEqual(layout["pages"], 3)
            self.assertEqual(headers["x-scourge-state-revision"], revision)

            status, tweaks, headers = server.request_full(
                "GET", "/ui/contributions?host=tweaks")
            self.assertEqual(status, 200)
            self.assertEqual(tweaks["contract"], "ui.contributions@1")
            self.assertEqual(tweaks["state_revision"], revision)
            self.assertEqual(
                [entry["controls"][0]["id"]
                 for entry in tweaks["descriptors"]], ["tweak-one"])
            self.assertEqual(headers["x-scourge-state-revision"], revision)

            status, network = server.request(
                "GET", "/ui/contributions?host=network")
            self.assertEqual(status, 200)
            self.assertEqual(network["descriptors"], [])
            status, _ = server.request("GET", "/ui/contributions?host=bogus")
            self.assertEqual(status, 400)
            status, _ = server.request("GET", "/ui/contributions")
            self.assertEqual(status, 400)

            status, rebuilt, headers = server.request_full(
                "POST", "/layout/rebuild")
            self.assertEqual(status, 200)
            self.assertGreater(rebuilt["revision"], int(revision))
            self.assertEqual(headers["x-scourge-state-revision"],
                             str(rebuilt["revision"]))
            status, revision_body = server.request("GET", "/layout/rev")
            self.assertEqual(status, 200)
            self.assertEqual(revision_body["revision"], rebuilt["revision"])
            published = json.loads(
                (fixture.state / "ui" / "registry" / "tweaks.json").read_text())
            self.assertEqual(published["state_revision"],
                             str(rebuilt["revision"]))


class TileRegistryTests(PackageManagerTest):
    def tile_bundle(self, fixture: Fixture, package_id: str, tile_id: str,
                    order: int) -> Path:
        builder = BundleBuilder(
            self.root / f"bundle-{fixture.root.name}-{package_id}",
            package_id)
        add_adapter_tile(builder, tile_id, order)
        bundle = builder.build()
        fixture.sign(bundle)
        return bundle

    def install_tile(self, fixture: Fixture, bundle: Path) -> None:
        plan = fixture.plan(bundle)
        self.assertTrue(any(
            warning["family"] == "package-ui"
            for warning in fixture.hard_warnings(plan)))
        fixture.apply(bundle, plan=plan)

    def test_duplicate_tile_across_packages_is_refused_before_writes(self) -> None:
        fixture = self.fixture("duplicate")
        fixture.parked()
        first = self.tile_bundle(fixture, "tile-one", "shared-tile", 10)
        self.install_tile(fixture, first)
        second = self.tile_bundle(fixture, "tile-two", "shared-tile", 20)

        result = fixture.run("plan", str(second), "--json", "--gates",
                             str(fixture.gates))
        self.assertNotEqual(result.returncode, 0)
        self.assertIn("already registered", result.stderr)
        self.assertIn("tile-one", result.stderr)
        self.assertFalse(fixture.destination(
            "/app/share/AppHomeScreen/qml_eco3.0/component/"
            "scourge-packages/tile-two/Tile.qml").exists())
        self.assertIsNone(fixture.installed("tile-two"))

    def test_install_order_preserves_sorted_receipt_projection(self) -> None:
        forward = self.fixture("forward")
        forward.parked()
        a = self.tile_bundle(forward, "order-a", "tile-a", 20)
        b = self.tile_bundle(forward, "order-b", "tile-b", 10)
        self.install_tile(forward, a)
        self.install_tile(forward, b)

        reverse = self.fixture("reverse")
        reverse.parked()
        a_reverse = self.tile_bundle(reverse, "order-a", "tile-a", 20)
        b_reverse = self.tile_bundle(reverse, "order-b", "tile-b", 10)
        self.install_tile(reverse, b_reverse)
        self.install_tile(reverse, a_reverse)

        forward_ids = [entry["id"] for entry in forward.list()]
        reverse_ids = [entry["id"] for entry in reverse.list()]
        self.assertEqual(forward_ids, sorted(forward_ids))
        self.assertEqual(reverse_ids, sorted(reverse_ids))
        self.assertEqual(forward_ids, reverse_ids)
        forward_tiles = {
            package_id: forward.installed(package_id)["ui_tiles"]
            for package_id in ("order-a", "order-b")
        }
        reverse_tiles = {
            package_id: reverse.installed(package_id)["ui_tiles"]
            for package_id in ("order-a", "order-b")
        }
        self.assertEqual(forward_tiles, reverse_tiles)
        self.assertEqual(forward_tiles["order-a"][0]["tile_id"], "tile-a")
        self.assertEqual(forward_tiles["order-a"][0]["order"], 20)
        self.assertEqual(forward_tiles["order-b"][0]["tile_id"], "tile-b")
        self.assertEqual(forward_tiles["order-b"][0]["order"], 10)

        # A later plan must not depend on which package was installed first:
        # the live-state identity sorts receipts and both fixtures bumped the
        # registry counter twice. Layout placement is still not asserted.
        later = BundleBuilder(self.root / "bundle-order-c", "order-c")
        add_adapter_tile(later, "tile-c", 30)
        later_bundle = later.build()
        forward.sign(later_bundle)
        reverse.sign(later_bundle)
        forward_plan = forward.plan(later_bundle)
        reverse_plan = reverse.plan(later_bundle)
        self.assertEqual(forward_plan["plan_id"], reverse_plan["plan_id"])
        self.assertEqual(forward_plan["consent_fp"],
                         reverse_plan["consent_fp"])
        self.assertEqual(forward_plan["files"], reverse_plan["files"])

    def test_layout_places_sorts_and_compacts(self) -> None:
        fixture = self.fixture("layout")
        fixture.parked()
        fixture.write_oem_layout(OEM_OCCUPIED)
        self.install_tile(fixture, self.tile_bundle(fixture, "order-b", "tile-b", 20))
        self.install_tile(fixture, self.tile_bundle(fixture, "order-a", "tile-a", 10))
        self.install_tile(fixture, self.tile_bundle(fixture, "order-c", "tile-c", 30))

        first = fixture.layout()
        self.assertEqual(first["schema"], 1)
        self.assertEqual(first["pages"], 3)
        self.assertTrue(first["fallback_available"])
        self.assertEqual([tile["tile_id"] for tile in first["tiles"]],
                         ["tile-a", "tile-b", "tile-c"])
        self.assertEqual(
            [(tile["page"], tile["cell"]) for tile in first["tiles"]],
            [(1, 7), (1, 8), (1, 9)])

        fixture.remove("order-b")
        second = fixture.layout()
        self.assertEqual([tile["tile_id"] for tile in second["tiles"]],
                         ["tile-a", "tile-c"])
        self.assertEqual(
            [(tile["page"], tile["cell"]) for tile in second["tiles"]],
            [(1, 7), (1, 8)])
        self.assertGreater(int(second["revision"]), int(first["revision"]))

    def test_layout_overflow_routes_to_all_apps_and_corrupt_registry_rebuilds(self) -> None:
        fixture = self.fixture("layout-full")
        fixture.parked()
        fixture.write_oem_layout(OEM_OCCUPIED)
        self.install_tile(fixture, self.tile_bundle(fixture, "base", "tile-00", 0))
        receipt = fixture.installed("base")
        installed_dir = fixture.state / "state" / "installed"
        for index in range(1, 55):
            value = dict(receipt)
            value["id"] = f"overflow-{index:02d}"
            value["ui_tiles"] = [{
                "tile_id": f"tile-{index:02d}",
                "order": index,
                "display_name": f"tile-{index:02d}",
            }]
            value["files"] = []
            value["ui_contributions"] = []
            (installed_dir / f"overflow-{index:02d}.json").write_text(
                json.dumps(value))

        full = fixture.layout()
        self.assertEqual(len(full["tiles"]), 18)
        self.assertEqual(len(full["all_apps"]), 37)
        self.assertEqual(full["all_apps"][0]["reason"], "no free cell")

        layout_path = fixture.state / "ui" / "layout.json"
        layout_path.write_text("{not json")
        rebuilt = fixture.layout(rebuild=True)
        self.assertGreater(int(rebuilt["revision"]), int(full["revision"]))
        self.assertEqual(len(rebuilt["tiles"]) + len(rebuilt["all_apps"]), 55)
        document = json.loads(layout_path.read_text())
        self.assertEqual(document["schema"], 1)
        registry = json.loads(
            (fixture.state / "ui" / "registry" / "tweaks.json").read_text())
        self.assertEqual(registry["contract"], "ui.contributions@1")

    def test_layout_overflow_without_all_apps_blocks_before_writes(self) -> None:
        fixture = self.fixture("layout-no-allapps")
        fixture.parked()
        fixture.write_oem_layout([], pages=1, cells_per_page=1, all_apps=False)
        self.install_tile(
            fixture, self.tile_bundle(fixture, "tile-one", "tile-one", 10))
        second = self.tile_bundle(fixture, "tile-two", "tile-two", 20)
        transactions = len(fixture.transactions())

        plan = fixture.run("plan", str(second), "--json", "--gates",
                           str(fixture.gates))
        self.assertNotEqual(plan.returncode, 0)
        self.assertIn("All Apps host is unavailable", plan.stderr)
        applied = fixture.run("apply", str(second), "--approve", "--gates",
                              str(fixture.gates))
        self.assertNotEqual(applied.returncode, 0)
        self.assertIn("All Apps host is unavailable", applied.stderr)
        self.assertFalse(fixture.destination(
            "/app/share/AppHomeScreen/qml_eco3.0/component/"
            "scourge-packages/tile-two/Tile.qml").exists())
        self.assertIsNone(fixture.installed("tile-two"))
        self.assertEqual(len(fixture.transactions()), transactions)

        receipt = fixture.installed("tile-one")
        overflow = dict(receipt)
        overflow["id"] = "tile-two"
        overflow["ui_tiles"] = [{
            "tile_id": "tile-two",
            "order": 20,
            "display_name": "tile-two",
        }]
        overflow["files"] = []
        overflow["ui_contributions"] = []
        (fixture.state / "state" / "installed" / "tile-two.json").write_text(
            json.dumps(overflow, indent=2) + "\n")
        document = fixture.run("layout", "--json")
        self.assertNotEqual(document.returncode, 0)
        self.assertIn("All Apps host is unavailable", document.stderr)

    def test_adoption_verifies_snapshots_and_removal_returns_unmanaged(self) -> None:
        fixture = self.fixture("adopt")
        fixture.parked()
        inventory = fixture.fs / "rw_data" / "legacy"
        write_file(inventory / "bin", b"legacy")
        write_file(inventory / "config" / "keep", b"owner")
        fixture.write_legacy_catalog([legacy_catalog_package()])

        dry = fixture.run("adopt", "legacy", "--json")
        self.assertEqual(dry.returncode, 0, dry.stderr)
        self.assertEqual(json.loads(dry.stdout)["status"], "verified")
        self.assertIsNone(fixture.installed("legacy-app"))

        adopted = fixture.run("adopt", "legacy", "--approve", "--json")
        self.assertEqual(adopted.returncode, 0, adopted.stderr)
        result = json.loads(adopted.stdout)
        self.assertEqual(result["status"], "adopted")
        receipt = fixture.installed("legacy-app")
        self.assertEqual(receipt["provenance"], "legacy-adopted")
        self.assertTrue(Path(receipt["adoption_backup"]).is_dir())

        removed = fixture.remove("legacy-app")
        self.assertEqual(removed.returncode, 0, removed.stderr)
        self.assertIsNone(fixture.installed("legacy-app"))
        self.assertEqual((inventory / "bin").read_bytes(), b"legacy")
        self.assertEqual((inventory / "config" / "keep").read_bytes(), b"owner")

        write_file(inventory / "unknown", b"extra")
        refused = fixture.run("adopt", "legacy", "--approve", "--json")
        self.assertNotEqual(refused.returncode, 0)
        self.assertIn("unknown file", refused.stderr)
        self.assertIsNone(fixture.installed("legacy-app"))

    def test_adapter_gate_covers_1280_and_all_apps_fallback(self) -> None:
        """Run the existing first-party adapter gate as 1280/All Apps evidence.

        This is the adapter's own qmltestrunner fixture, not a manager-derived
        registry test and not a car result. It is included because the package
        layout contract (1280/1920, overflow block, All Apps routing) lives in
        the adapter lane; the manager currently has no layout writer.
        """
        runner = (os.environ.get("QMLTESTRUNNER")
                  or shutil.which("qmltestrunner")
                  or "/usr/lib/qt6/bin/qmltestrunner")
        if not (Path(runner).is_file() or shutil.which(runner)):
            self.skipTest(
                "Qt 6 qmltestrunner is not installed; 1280 adapter gate skipped")
        output = self.root / "adapter-spike"
        result = subprocess.run(
            ["sh", "packages/ui-adapter-spike/tests/test_adapter.sh"],
            cwd=REPO,
            env={**os.environ, "SCOURGE_ADAPTER_OUT": str(output)},
            text=True,
            capture_output=True,
            timeout=90,
            check=False,
        )
        combined = result.stdout + result.stderr
        self.assertEqual(result.returncode, 0, combined[-2500:])
        self.assertIn("0 failed", combined)
        self.assertIn("PASS: home-narrow.png [1280, 720]", combined)
        self.assertIn("PASS: blocked-narrow.png [1280, 720]", combined)
        self.assertIn("PASS: routed-narrow.png [1280, 720]", combined)
        self.assertIn("PASS: allapps-narrow.png [1280, 720]", combined)


if __name__ == "__main__":
    unittest.main()
