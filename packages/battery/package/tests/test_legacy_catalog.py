#!/usr/bin/env python3
# SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
# SPDX-License-Identifier: AGPL-3.0-only
"""Offline tests for the Battery legacy adoption catalog (schema 2).

Covers the generator and its `--validate` mode: a valid generation, the
contract schema, capture-pending never being promoted, duplicate set ids /
paths / patched host hashes, a missing restore source, no `any_of` reaching the
output, a source-complete captured set, deterministic bytes, and the tracked
`legacy_catalog.json` staying current with the tracked evidence.

The fail-closed edges are covered explicitly: a captured set without its
`intake_set_id` link (or with one that resolves to no intake set), an intake
set that is `lab-only`, `vendor-pin` or an unknown status, a non-production or
still-blocked intake set, an external unit that disagrees with the package
service, and a stock restore artifact that is outside the repository, missing,
git-ignored, or whose size/mode/hash disagree with the declared pin.

Every fixture is a copy of the tracked JSON in a disposable directory under the
test temp root; the tracked files are never rewritten, no car or VM is touched
and nothing shells out to systemctl, sudo or mount.
"""

from __future__ import annotations

import copy
import hashlib
import json
import os
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

TESTS = Path(__file__).resolve().parent
PACKAGE = TESTS.parent
BATTERY = PACKAGE.parent
REPO = BATTERY.parents[1]
TOOL = PACKAGE / "build_legacy_catalog.py"
INVENTORY = PACKAGE / "adopt_inventory.json"
PRIORS = PACKAGE / "legacy_priors.json"
VENDOR_PINS = PACKAGE / "vendor_pins.json"
INTAKE = PACKAGE / "legacy_assets.json"
TRACKED_CATALOG = PACKAGE / "legacy_catalog.json"
SCHEMA = REPO / "packages/manager/contract/adoption-catalog-v2.schema.json"
STOCK_BACKUP = (BATTERY / "backup/AppHomeScreen/qml_eco3.0/HomeScreen"
                / "QHMI_HomeScreenMain_Advanced.qml")
IGNORED_ARTIFACT = REPO / "config/update_gates.json"
STOCK_SHA = "6ae95ac5a8b0361e3eb22c8f4f147277efd8f79da21fa6cdf03750cb250e7b9a"
DAEMON_SHA = "b16ad049cbc277d823ef9e7ae989f634b605623cba9cf824c1cda9d6c0082b0b"
PATCHED = (
    "d8271348ea6d9beec67fa080ff9faefadeafa00a075b5dfca68fdc8158c994cf",
    "918b86a5b8c864904bf8d4d458c556c0b75fa4bd57e115b9c710b4ba5314ae88",
    "6cadb98011e4d052fc2d72cb5fcd880d7d467fec38a7842e0c7f5d83a3894af8",
    "a9583587de9f5b34d146397544fa2ea6f88394a3af8a797b5db4bf879f783963",
)
BASE = Path("/tmp/opencode") if Path("/tmp/opencode").is_dir() else None

sys.path.insert(0, str(PACKAGE))
import build_legacy_catalog as builder  # noqa: E402  (the tool under test)


def sha256_file(path: Path) -> str:
    return hashlib.sha256(path.read_bytes()).hexdigest()


class CatalogCase(unittest.TestCase):
    """A disposable copy of the tracked adoption evidence."""

    def setUp(self) -> None:
        self._tmp = tempfile.TemporaryDirectory(prefix="battery-catalog-",
                                                dir=BASE)
        self.addCleanup(self._tmp.cleanup)
        self.root = Path(self._tmp.name)
        self.inventory = json.loads(INVENTORY.read_text())
        self.priors = json.loads(PRIORS.read_text())
        self.vendor = json.loads(VENDOR_PINS.read_text())
        self.intake = json.loads(INTAKE.read_text())
        self.catalog = self.root / "legacy_catalog.json"

    # -- helpers -----------------------------------------------------------
    def write(self, name: str, value: object) -> Path:
        path = self.root / name
        path.write_text(json.dumps(value, indent=2) + "\n")
        return path

    def base_args(self, catalog: Path | None = None) -> list[str]:
        return [
            sys.executable, str(TOOL),
            "--inventory", str(self.write("adopt_inventory.json", self.inventory)),
            "--priors", str(self.write("legacy_priors.json", self.priors)),
            "--vendor-pins", str(self.write("vendor_pins.json", self.vendor)),
            "--intake", str(self.write("legacy_assets.json", self.intake)),
            "--catalog", str(catalog or self.catalog),
        ]

    def run_tool(self, *extra: str, catalog: Path | None = None,
                 tracked: bool = False) -> subprocess.CompletedProcess[str]:
        args = ([sys.executable, str(TOOL), "--catalog",
                 str(catalog or self.catalog)] if tracked
                else self.base_args(catalog))
        return subprocess.run([*args, *extra], capture_output=True, text=True,
                              env=dict(os.environ))

    def generate(self) -> dict:
        result = self.run_tool()
        self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
        return json.loads(self.catalog.read_text())

    def assert_fails(self, result: subprocess.CompletedProcess[str],
                     *fragments: str) -> None:
        output = result.stdout + result.stderr
        self.assertNotEqual(result.returncode, 0, output)
        for fragment in fragments:
            self.assertIn(fragment, output)

    def package(self, catalog: dict) -> dict:
        return catalog["packages"][0]

    def capture_set(self) -> None:
        """Make s2 a complete, explicitly pinned captured set."""
        record = self.inventory["sets"][1]
        record["capture_status"] = "captured"
        record["set_source"] = f"owner-asset:{DAEMON_SHA}"
        record["blocked_by"] = []
        intake_set = self.intake["sets"][1]
        intake_set["capture_status"] = "owner-provided"
        intake_set["set_source"] = f"owner-asset:{DAEMON_SHA}"
        intake_set["blocked_by"] = []
        intake_set["production"] = True


class GenerationTests(CatalogCase):
    def test_valid_generation(self) -> None:
        catalog = self.generate()
        self.assertEqual(sorted(catalog), ["packages", "schema"])
        self.assertEqual(catalog["schema"], 2)
        package = self.package(catalog)
        self.assertEqual(package["legacy_id"], "battery.legacy")
        self.assertEqual(package["package"], "battery")
        self.assertEqual(package["lineage"], "scourge.legacy.battery")
        self.assertEqual(package["display_name"], "Battery (legacy installer)")
        self.assertEqual(package["inventory_path"], "/rw_data/battery")
        self.assertEqual(package["service"], "battery-daemon.service")
        self.assertEqual(package["service_probe"],
                         {"port": 8088, "process": "battery_daemon"})
        self.assertEqual(package["restore_source"],
                         "/rw_data/battery/backup/latest")
        self.assertEqual(package["migration"], {})
        self.assertEqual(package["provides"],
                         [{"name": "scourge.legacy.battery", "version": 1}])
        self.assertEqual([entry["set_id"] for entry in package["sets"]], ["s2"])
        entry = package["sets"][0]
        self.assertEqual(entry["capture_status"], "capture-pending")
        self.assertEqual([item["path"] for item in entry["files"]],
                         ["/rw_data/battery/battery_daemon",
                          "/rw_data/battery/bin/CANService"])
        self.assertEqual(entry["external_files"],
                         [{"path": "/etc/systemd/system/battery-daemon.service",
                           "sha256": "89a35bd4bd21d0e16ecb4f1404462f406a909c1d"
                                     "32126b9264c1a60d9304fd45",
                           "size": 1271, "mode": 420}])
        self.assertEqual(entry["owner_links"], [])
        self.assertEqual(entry["owner_data"], ["/rw_data/battery"])
        self.assertEqual(entry["accounts"], [])
        self.assertEqual(len(package["host_variants"]), 4)
        self.assertEqual({variant["patched_sha256"] for variant in
                          package["host_variants"]}, set(PATCHED))
        for variant in package["host_variants"]:
            self.assertEqual(set(variant), {"patched_sha256", "restore_sha256",
                                            "restore_source", "size", "mode"})
            self.assertEqual(variant["restore_sha256"], STOCK_SHA)
            self.assertEqual(variant["restore_source"],
                             "/rw_data/battery/backup/latest/"
                             "QHMI_HomeScreenMain_Advanced.qml")
            self.assertEqual(variant["size"], 20258)
            self.assertEqual(variant["mode"], 0o755)

    def test_set_source_pins_the_tracked_evidence_document(self) -> None:
        catalog = self.generate()
        digest = sha256_file(self.root / "adopt_inventory.json")
        self.assertEqual(self.package(catalog)["sets"][0]["set_source"],
                         f"legacy-installer:{digest}")

    def test_output_passes_the_contract_schema(self) -> None:
        catalog = self.generate()
        schema = json.loads(SCHEMA.read_text())
        self.assertEqual(builder.schema_findings(catalog, schema), [])
        self.assertEqual(builder.reject_forbidden_keys(catalog), [])
        self.assertEqual(builder.cross_field_findings(catalog), [])

        broken = copy.deepcopy(catalog)
        del broken["packages"][0]["service_probe"]
        self.assertTrue(builder.schema_findings(broken, schema))

        wrong_schema = copy.deepcopy(catalog)
        wrong_schema["schema"] = 1
        self.assertTrue(builder.schema_findings(wrong_schema, schema))

        extra_field = copy.deepcopy(catalog)
        extra_field["packages"][0]["sets"][0]["any_of"] = []
        self.assertTrue(builder.schema_findings(extra_field, schema))

    def test_no_any_of_or_prefix_matching_reaches_the_output(self) -> None:
        self.generate()
        raw = self.catalog.read_text()
        for token in ("any_of", "sha256_prefix"):
            self.assertNotIn(token, raw)
        self.assertEqual(
            builder.reject_forbidden_keys({"files": [{"any_of": ["a"]}]}),
            ["$.files[0]: any_of is schema-1 hash matching; a set is one "
             "complete captured file list"])
        # One complete pin per file: no alternatives, no cross-product.
        entry = self.package(json.loads(raw))["sets"][0]
        for item in entry["files"] + entry["external_files"]:
            self.assertEqual(set(item), {"path", "sha256", "size", "mode"}, item)

    def test_validate_accepts_the_tracked_catalog(self) -> None:
        result = self.run_tool("--validate", catalog=TRACKED_CATALOG,
                               tracked=True)
        self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
        self.assertTrue(result.stdout.startswith("PASS: legacy catalog"),
                        result.stdout)
        self.assertIn("schema 2", result.stdout)
        self.assertIn("capture-pending", result.stdout)

    def test_validate_rejects_a_tampered_catalog(self) -> None:
        good = self.root / "good.json"
        self.run_tool(catalog=good, tracked=True)
        result = self.run_tool("--validate", catalog=good, tracked=True)
        self.assertEqual(result.returncode, 0, result.stdout + result.stderr)

        document = json.loads(good.read_text())
        document["packages"][0]["sets"][0]["capture_status"] = "captured"
        tampered = self.root / "tampered.json"
        tampered.write_text(json.dumps(document, indent=2) + "\n")
        result = self.run_tool("--validate", catalog=tampered, tracked=True)
        self.assert_fails(result, "FAIL", "capture-pending")
        self.assertIn("FAIL: legacy catalog", result.stderr)


class DeterminismTests(CatalogCase):
    def test_same_input_bytes_produce_the_same_catalog_bytes(self) -> None:
        first = self.root / "first.json"
        second = self.root / "second.json"
        self.assertEqual(self.run_tool(catalog=first).returncode, 0)
        self.assertEqual(self.run_tool(catalog=second).returncode, 0)
        self.assertEqual(first.read_bytes(), second.read_bytes())

    def test_tracked_catalog_is_current(self) -> None:
        fresh = self.root / "fresh.json"
        result = self.run_tool(catalog=fresh, tracked=True)
        self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
        self.assertEqual(
            fresh.read_bytes(), TRACKED_CATALOG.read_bytes(),
            "packages/battery/package/legacy_catalog.json is stale: rerun "
            "build_legacy_catalog.py")


class CaptureStatusTests(CatalogCase):
    def test_capture_pending_is_never_promoted(self) -> None:
        catalog = self.generate()
        package = self.package(catalog)
        self.assertEqual([entry["capture_status"] for entry in package["sets"]],
                         ["capture-pending"])
        # s1 has no A1 file list at all, so it is withheld instead of being
        # written as a set that only looks adoptable.
        self.assertEqual([entry["set_id"] for entry in package["sets"]], ["s2"])
        self.assertNotIn("17fc8bf2", self.catalog.read_text())

    def test_a_captured_claim_with_blockers_fails_closed(self) -> None:
        self.inventory["sets"][1]["capture_status"] = "captured"
        self.inventory["sets"][1]["set_source"] = f"owner-asset:{DAEMON_SHA}"
        self.assert_fails(self.run_tool(), "claims captured but still lists "
                                          "blocked_by", "never promoted")

    def test_a_captured_claim_without_a_recorded_pin_fails_closed(self) -> None:
        record = self.inventory["sets"][1]
        record["capture_status"] = "captured"
        record["blocked_by"] = []
        self.intake["sets"][1]["capture_status"] = "owner-provided"
        self.intake["sets"][1]["blocked_by"] = []
        self.assert_fails(self.run_tool(),
                          "a captured set needs the recorded",
                          "legacy-installer pin")

    def test_a_pending_set_stays_pending_even_when_every_pin_is_known(self) -> None:
        catalog = self.generate()
        entry = self.package(catalog)["sets"][0]
        self.assertEqual(entry["capture_status"], "capture-pending")
        self.assertNotIn("captured", [item["capture_status"] for item in
                                      self.package(catalog)["sets"]])

    def test_source_complete_set_is_accepted(self) -> None:
        self.capture_set()
        catalog = self.generate()
        entry = self.package(catalog)["sets"][0]
        self.assertEqual(entry["capture_status"], "captured")
        self.assertEqual(entry["set_source"], f"owner-asset:{DAEMON_SHA}")
        self.assertEqual({item["path"] for item in entry["files"]},
                         {"/rw_data/battery/battery_daemon",
                          "/rw_data/battery/bin/CANService"})
        result = self.run_tool("--validate")
        self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
        self.assertIn("1 captured", result.stdout)

    def test_an_owner_asset_pin_must_name_a_member(self) -> None:
        self.capture_set()
        self.inventory["sets"][1]["set_source"] = "owner-asset:" + "c" * 64
        self.assert_fails(self.run_tool(), "must name a pinned member")

    # -- the intake link is mandatory for a captured set ---------------------
    def test_a_captured_set_without_an_intake_link_fails_closed(self) -> None:
        self.capture_set()
        del self.inventory["sets"][1]["intake_set_id"]
        self.assert_fails(self.run_tool(),
                          "claims captured but carries no 'intake_set_id' link",
                          "a captured set requires its legacy_assets.json set")

    def test_a_captured_set_with_an_unknown_intake_link_fails_closed(self) -> None:
        self.capture_set()
        self.inventory["sets"][1]["intake_set_id"] = "S9"
        self.assert_fails(self.run_tool(), "is not a legacy_assets.json set")

    def test_a_pending_set_may_omit_the_intake_link(self) -> None:
        # Only a captured claim needs the link: a pending set stays
        # unadoptable either way, so the evidence stays as recorded.
        del self.inventory["sets"][1]["intake_set_id"]
        catalog = self.generate()
        self.assertEqual(self.package(catalog)["sets"][0]["capture_status"],
                         "capture-pending")

    # -- the linked intake set must be production-eligible -------------------
    def test_a_lab_only_intake_set_is_never_captured(self) -> None:
        self.capture_set()
        self.intake["sets"][1]["capture_status"] = "lab-only"
        self.assert_fails(self.run_tool(),
                          "records capture_status 'lab-only'",
                          "owner-provided", "never 'lab-only'")

    def test_an_unknown_intake_status_is_never_captured(self) -> None:
        self.capture_set()
        self.intake["sets"][1]["capture_status"] = "trust-me"
        self.assert_fails(self.run_tool(),
                          "capture_status 'trust-me' is not one of")

    def test_a_vendor_pin_intake_set_is_never_captured(self) -> None:
        self.capture_set()
        self.intake["sets"][1]["capture_status"] = "vendor-pin"
        self.assert_fails(self.run_tool(), "records capture_status 'vendor-pin'")

    def test_a_non_production_intake_set_is_never_captured(self) -> None:
        self.capture_set()
        self.intake["sets"][1]["production"] = False
        self.assert_fails(self.run_tool(),
                          "production is False",
                          "needs the intake set marked production")

    def test_an_intake_set_with_blockers_is_never_captured(self) -> None:
        self.capture_set()
        self.intake["sets"][1]["blocked_by"] = ["installer manifest.md5"]
        self.assert_fails(self.run_tool(),
                          "legacy_assets.json still lists blockers")


class DuplicateTests(CatalogCase):
    def test_duplicate_set_ids_are_rejected(self) -> None:
        self.inventory["sets"].append(copy.deepcopy(self.inventory["sets"][1]))
        self.assert_fails(self.run_tool(), "duplicate set_id")

    def test_duplicate_paths_are_rejected(self) -> None:
        members = self.inventory["sets"][1]["members"]
        members.append(copy.deepcopy(members[0]))
        self.assert_fails(self.run_tool(), "is declared twice")

    def test_duplicate_patched_hashes_are_rejected(self) -> None:
        self.inventory["host_variants"].append(
            copy.deepcopy(self.inventory["host_variants"][0]))
        self.assert_fails(self.run_tool(), "mapped more than once")

    def test_unknown_keys_are_rejected(self) -> None:
        self.inventory["sets"][1]["members"][0]["any_of"] = [DAEMON_SHA]
        self.assert_fails(self.run_tool(), "unknown key(s) ['any_of']")


class RestoreSourceTests(CatalogCase):
    def test_an_undeclared_restore_variant_fails_closed(self) -> None:
        self.inventory["host_variants"][0]["restore"] = "not-declared"
        self.assert_fails(self.run_tool(),
                          "is not a declared restore variant",
                          "the restore source is required")

    def test_a_missing_restore_variant_fails_closed(self) -> None:
        self.inventory["restore_variants"] = []
        self.assert_fails(self.run_tool(), "the restore source is required")

    def test_a_stock_backup_must_be_an_explicit_candidate(self) -> None:
        del self.inventory["restore_variants"][0]["explicit_restore_candidate"]
        self.assert_fails(self.run_tool(), "explicit restore candidate")

    def test_a_stock_candidate_must_match_its_tracked_artifact(self) -> None:
        if not STOCK_BACKUP.is_file():
            self.skipTest("SKIP: the tracked stock backup artifact is absent")
        self.inventory["restore_variants"][0]["sha256"] = "f" * 64
        self.assert_fails(self.run_tool(), "hashes to", "not the declared")

    def test_a_stock_candidate_needs_the_artifact_it_was_hashed_from(self) -> None:
        del self.inventory["restore_variants"][0]["artifact"]
        self.assert_fails(self.run_tool(), "needs the tracked 'artifact'")

    def test_a_stock_candidate_artifact_must_be_present(self) -> None:
        self.inventory["restore_variants"][0]["artifact"] = \
            "packages/battery/backup/not-here/QHMI_HomeScreenMain_Advanced.qml"
        self.assert_fails(self.run_tool(), "tracked artifact", "is missing")

    def test_a_stock_candidate_artifact_must_be_inside_the_repository(self) -> None:
        outside = self.root / "outside.qml"
        outside.write_bytes(b"not the stock backup\n")
        self.inventory["restore_variants"][0]["artifact"] = str(outside)
        self.assert_fails(self.run_tool(),
                          "must be inside the repository")

    def test_a_stock_candidate_artifact_must_be_git_tracked(self) -> None:
        # `config/update_gates.json` is a real in-repo file that .gitignore
        # excludes: matching bytes are never proof of tracked evidence.
        if not IGNORED_ARTIFACT.is_file():
            self.skipTest("SKIP: the git-ignored config/update_gates.json is "
                          "absent here")
        listed = subprocess.run(
            ["git", "-C", str(REPO), "ls-files", "--error-unmatch", "--",
             IGNORED_ARTIFACT.relative_to(REPO).as_posix()],
            capture_output=True, text=True)
        self.assertNotEqual(listed.returncode, 0,
                            "fixture drift: config/update_gates.json became "
                            "tracked")
        self.inventory["restore_variants"][0]["artifact"] = \
            "config/update_gates.json"
        self.assert_fails(self.run_tool(),
                          "is not git-tracked",
                          "an ignored or untracked file is not tracked evidence")

    def test_a_stock_candidate_artifact_must_match_its_size(self) -> None:
        if not STOCK_BACKUP.is_file():
            self.skipTest("SKIP: the tracked stock backup artifact is absent")
        self.inventory["restore_variants"][0]["size"] = 20259
        self.assert_fails(self.run_tool(), "bytes, not the declared 20259")

    def test_a_stock_candidate_artifact_must_match_its_mode(self) -> None:
        if not STOCK_BACKUP.is_file():
            self.skipTest("SKIP: the tracked stock backup artifact is absent")
        self.inventory["restore_variants"][0]["mode"] = "0644"
        self.assert_fails(self.run_tool(), "not the declared 0644")

    def test_a_half_specified_override_is_a_usage_error(self) -> None:
        result = self.run_tool("--restore-sha256", "d" * 64)
        self.assertEqual(result.returncode, 2)
        self.assertIn("go together", result.stderr)

    def test_an_override_pins_the_owners_own_backup(self) -> None:
        digest = "e" * 64
        extra = ("--restore-sha256", digest,
                 "--restore-source", "/rw_data/battery/backup/latest/"
                                     "QHMI_HomeScreenMain_Advanced.qml",
                 "--restore-size", "20333")
        result = self.run_tool(*extra)
        self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
        catalog = json.loads(self.catalog.read_text())
        for variant in self.package(catalog)["host_variants"]:
            self.assertEqual(variant["restore_sha256"], digest)
            self.assertEqual(variant["size"], 20333)
        self.assertEqual(self.run_tool("--validate", *extra).returncode, 0)
        without = self.run_tool("--validate")
        self.assert_fails(without, "restore_sha256: expected", "FAIL")


class ServiceUnitTests(CatalogCase):
    def test_an_external_unit_must_match_the_package_service(self) -> None:
        component = next(item for item in self.inventory["components"]
                         if item["name"] == "battery-daemon.service")
        component["path"] = "/etc/systemd/system/battery-helper.service"
        self.assert_fails(self.run_tool(),
                          "external unit battery-helper.service disagrees "
                          "with the package service battery-daemon.service")


class EvidenceTests(CatalogCase):
    def test_unknown_schemas_are_rejected(self) -> None:
        self.inventory["schema"] = 3
        self.assert_fails(self.run_tool(), "schema must be 2")

    def test_an_unknown_inventory_key_is_rejected(self) -> None:
        self.inventory["host_variant"] = self.inventory.pop("host_variants")
        self.assert_fails(self.run_tool(), "unknown key(s) ['host_variant']")

    def test_unknown_priors_schema_is_rejected(self) -> None:
        self.priors["schema"] = 2
        self.assert_fails(self.run_tool(), "schema must be 1")

    def test_missing_pins_are_rejected(self) -> None:
        component = self.inventory["components"][0]
        component["pin_source"] = "legacy_priors:not-a-component"
        self.assert_fails(self.run_tool(),
                          "names no legacy_priors.json entry")

    def test_an_unrecorded_set_member_hash_is_rejected(self) -> None:
        self.inventory["sets"][1]["members"][0]["sha256"] = "0" * 64
        self.assert_fails(self.run_tool(), "is not a recorded pin")

    def test_a_malformed_prior_is_rejected(self) -> None:
        self.priors["files"]["battery_daemon"][0]["sha256"] = "b16ad049"
        self.assert_fails(self.run_tool(), "sha256 must be 64 lowercase hex")

    def test_an_intake_pin_that_disagrees_is_rejected(self) -> None:
        record = next(entry for entry in self.intake["assets"]
                      if entry["id"] == "CANService")
        record["sha256"] = "9" * 64
        self.assert_fails(self.run_tool(), "is not an inventory pin")

    def test_tracked_catalog_pins_resolve_to_tracked_evidence(self) -> None:
        catalog = json.loads(TRACKED_CATALOG.read_text())
        entry = self.package(catalog)["sets"][0]
        priors = json.loads(PRIORS.read_text())["files"]
        vendor = json.loads(VENDOR_PINS.read_text())["files"]
        known = set()
        for entries in priors.values():
            known.update((item["sha256"], item["size"]) for item in entries)
        known.update((item["sha256"], item["size"]) for item in vendor.values())
        for item in entry["files"] + entry["external_files"]:
            self.assertIn((item["sha256"], item["size"]), known, item["path"])
        components = {component["name"]: component
                      for component in json.loads(INVENTORY.read_text())
                      ["components"]}
        by_path = {component["path"]: component
                   for component in components.values()}
        for item in entry["files"] + entry["external_files"]:
            component = by_path[item["path"]]
            self.assertEqual(f"0{item['mode']:03o}", component["mode"],
                             item["path"])
        for variant in self.package(catalog)["host_variants"]:
            self.assertEqual(variant["restore_sha256"], STOCK_SHA)
        if STOCK_BACKUP.is_file():
            self.assertEqual(sha256_file(STOCK_BACKUP), STOCK_SHA)
        daemon = components["battery_daemon"]
        self.assertEqual(daemon["pin_source"], "legacy_priors:battery_daemon")
        self.assertEqual(
            [item["size"] for item in priors["battery_daemon"]
             if item["sha256"] == DAEMON_SHA],
            [1165576])


if __name__ == "__main__":
    unittest.main()
