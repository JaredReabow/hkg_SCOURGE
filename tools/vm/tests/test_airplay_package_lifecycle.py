# SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
# SPDX-License-Identifier: AGPL-3.0-only

"""P4a: the real AirPlay bundles through manager apply/remove/reinstall.

Opt-in: the cases need the built manager binaries
(``packages/manager/scripts/build.sh`` or ``SCOURGE_MANAGER_BIN_DIR``). Without
them the module skips with the build instruction, exactly like
``test_package_manager``; a stale manager build fails rather than pretending to
pass. Every case builds the real ``.scpkg`` from tracked sources with fake
receiver/helper executables, extracts the archive and drives the real
``scourge-pkg`` against a disposable root and a fake systemctl. It never reads
OEM material, never touches a car and makes no car-validation claim.
"""
from __future__ import annotations

import json
import os
import re
import subprocess
import sys
import tarfile
import tempfile
import unittest
from pathlib import Path

from harness.package_manager import (
    REPO,
    FakeSystemctl,
    Fixture,
    ManagerUnavailable,
    make_gates,
    require_manager_binary,
    sha256,
)

TMP_ROOT = Path("/tmp/opencode") if Path("/tmp/opencode").is_dir() else None
VARIANTS = ("airplay", "airplay-owner-override")
BUILD_SCRIPT = REPO / "packages/airplay/scripts/build_scpkg.py"


def repo_version() -> str:
    text = (REPO / "packages/airplay/app/Cargo.toml").read_text(
        encoding="utf-8")
    match = re.search(r'^version\s*=\s*"([^"]+)"', text, re.MULTILINE)
    if not match:
        raise AssertionError(
            "version not found in packages/airplay/app/Cargo.toml")
    return match.group(1)


def extract_bundle(archive: Path, destination: Path) -> None:
    """Extract one .scpkg with the same path rules the builder writes."""
    destination.mkdir(parents=True)
    with tarfile.open(archive, "r:gz") as tar:
        for member in tar.getmembers():
            if member.name.startswith("/") or ".." in Path(member.name).parts:
                raise AssertionError(f"unsafe archive member: {member.name}")
            target = destination / member.name
            if member.isdir():
                target.mkdir(parents=True, exist_ok=True)
                continue
            if not member.isfile():
                raise AssertionError(f"non-file archive member: {member.name}")
            target.parent.mkdir(parents=True, exist_ok=True)
            handle = tar.extractfile(member)
            if handle is None:
                raise AssertionError(f"cannot read archive member: {member.name}")
            target.write_bytes(handle.read())
            target.chmod(member.mode & 0o777)


class AirPlayPackageLifecycleTest(unittest.TestCase):
    @classmethod
    def setUpClass(cls) -> None:
        try:
            require_manager_binary()
        except ManagerUnavailable as error:
            raise unittest.SkipTest(str(error)) from error

        cls._tmp = tempfile.TemporaryDirectory(
            prefix="vm-airplay-lifecycle-", dir=TMP_ROOT)
        cls.work = Path(cls._tmp.name)
        fixtures = cls.work / "fake-bin"
        fixtures.mkdir()
        for name in ("airplay-receiver", "airplay-supervisor",
                     "airplay-helper"):
            path = fixtures / name
            path.write_text(f"#!/bin/sh\n# fake {name}\nexit 0\n",
                            encoding="utf-8")
            path.chmod(0o755)

        env = os.environ.copy()
        env.pop("SCOURGE_SIGNING_KEY", None)
        env["AIRPLAY_RECEIVER_BIN"] = str(fixtures / "airplay-receiver")
        env["AIRPLAY_OWNER_RECEIVER_BIN"] = str(fixtures / "airplay-receiver")
        env["AIRPLAY_SUPERVISOR_BIN"] = str(fixtures / "airplay-supervisor")
        env["AIRPLAY_HELPER_BIN"] = str(fixtures / "airplay-helper")
        version = repo_version()
        cls.bundles: dict[str, Path] = {}
        for variant in VARIANTS:
            out = cls.work / "out" / variant
            result = subprocess.run(
                [sys.executable, str(BUILD_SCRIPT), "--allow-unsigned",
                 "--no-build", "--without-audio", "--variant", variant,
                 "--out", str(out)],
                cwd=REPO, env=env, capture_output=True, text=True,
            )
            if result.returncode != 0:
                raise AssertionError(
                    f"bundle build failed for {variant}:\n{result.stderr[-2000:]}")
            archive = out / f"{variant}-{version}.scpkg"
            if not archive.is_file():
                raise AssertionError(f"bundle build wrote no {archive}")
            destination = cls.work / "bundles" / variant
            extract_bundle(archive, destination)
            cls.bundles[variant] = destination
        cls.manifests = {
            variant: json.loads(
                (cls.bundles[variant] / "manifest.json").read_text(
                    encoding="utf-8"))
            for variant in VARIANTS
        }
        cls.firmware = cls.manifests["airplay"]["firmware"][0]
        owner_firmware = cls.manifests["airplay-owner-override"]["firmware"]
        if owner_firmware != [cls.firmware]:
            raise AssertionError("the two AirPlay bundles disagree on firmware")

    @classmethod
    def tearDownClass(cls) -> None:
        cls._tmp.cleanup()

    def setUp(self) -> None:
        self._tmp = tempfile.TemporaryDirectory(
            prefix="vm-airplay-case-", dir=TMP_ROOT)
        self.root = Path(self._tmp.name)

    def tearDown(self) -> None:
        self._tmp.cleanup()

    def fixture(self, name: str,
                systemctl: FakeSystemctl | None = None) -> Fixture:
        if systemctl is None:
            systemctl = FakeSystemctl(self.root / name / "systemctl")
        fixture = Fixture(self.root / name, systemctl=systemctl)
        # The VM gate table must name the firmware the real manifest declares;
        # the manager checks equality at plan time.
        make_gates(fixture.gates, firmware=self.firmware)
        fixture.parked()
        return fixture

    def seed_data(self, fixture: Fixture, path: str, label: str) -> Path:
        """Model the receiver's first-start data; remove must preserve it."""
        data = fixture.destination(path)
        data.mkdir(parents=True, exist_ok=True)
        (data / "config.json").write_text(
            json.dumps({"owner": label}) + "\n", encoding="utf-8")
        (data / "receiver.log").write_text(
            f"{label} receiver log\n", encoding="utf-8")
        return data

    def assert_data(self, data: Path, label: str) -> None:
        self.assertTrue(data.is_dir(), f"{data} disappeared")
        self.assertEqual(json.loads((data / "config.json").read_text()),
                         {"owner": label})
        self.assertEqual((data / "receiver.log").read_text(),
                         f"{label} receiver log\n")

    def assert_installed(self, fixture: Fixture, variant: str) -> dict:
        manifest = self.manifests[variant]
        installed = fixture.installed(variant)
        self.assertIsNotNone(installed, f"{variant} has no installed receipt")
        self.assertEqual(installed["id"], manifest["id"])
        self.assertEqual(installed["lineage"], manifest["lineage"])
        self.assertEqual(len(installed["files"]), len(manifest["files"]))
        for entry in manifest["files"]:
            target = fixture.destination(entry["destination"])
            self.assertTrue(target.is_file(),
                            f"{entry['destination']} was not installed")
            self.assertEqual(sha256(target.read_bytes()), entry["sha256"],
                             entry["destination"])
        self.assertEqual(fixture.status(variant)["verify"], [],
                         f"{variant} receipt does not verify")
        return installed

    def assert_off(self, fixture: Fixture, variant: str,
                   calls: list[str]) -> None:
        installed = fixture.installed(variant)
        self.assertIsNotNone(installed)
        specs = installed["service_specs"]
        self.assertEqual(len(specs), 1)
        spec = specs[0]
        self.assertEqual(spec["unit"],
                         self.manifests[variant]["services"][0]["unit"])
        self.assertEqual(installed["services"], [spec["unit"]])
        self.assertFalse(spec.get("enable"), "the unit must install disabled")
        self.assertTrue(spec.get("runtime_control"),
                        "the receipt must keep the runtime grant")
        self.assertIsNone(spec.get("start"),
                          "the unit must install inactive")
        self.assertFalse(fixture.systemctl.active.exists(),
                         "the unit became active")
        self.assertFalse(fixture.systemctl.enabled.exists(),
                         "the unit became enabled")
        verbs = {line.split()[0] for line in calls if line.split()}
        unexpected = verbs & {"enable", "disable", "start", "restart"}
        self.assertFalse(unexpected,
                         f"apply used service activation verbs: {sorted(unexpected)}")

    def apply_bundle(self, fixture: Fixture, variant: str) -> dict:
        bundle = self.bundles[variant]
        plan = fixture.plan(bundle, allow_unsigned=True)
        fixture.apply(bundle, allow_unsigned=True, plan=plan)
        return plan

    def test_normal_apply_remove_reinstall_stays_off(self) -> None:
        fixture = self.fixture("normal")
        variant = "airplay"
        manifest = self.manifests[variant]
        data = self.seed_data(fixture, manifest["data"][0]["path"], "normal")

        calls_before = len(fixture.systemctl.calls())
        plan = self.apply_bundle(fixture, variant)
        apply_calls = fixture.systemctl.calls()[calls_before:]
        self.assertEqual(plan["id"], variant)
        self.assertFalse(
            [warning for warning in plan["warnings"]
             if warning["family"] == "airplay-owner-override"],
            "the normal bundle must not carry the owner-override H1")
        receipt = fixture.last_receipt()
        self.assertEqual(receipt["status"], "ok")
        self.assertEqual(receipt["action"], "apply")
        self.assertEqual(receipt["trust"], "unsigned")
        self.assertEqual(set(receipt["changed"]),
                         {entry["destination"] for entry in manifest["files"]})
        self.assert_installed(fixture, variant)
        self.assert_off(fixture, variant, apply_calls)
        self.assert_data(data, "normal")

        # The receiver's owner data and the /service observation outlive files;
        # removal must delete the state record while preserving the data.
        service_record = (fixture.state / "state" / "service"
                          / f"{variant}.json")
        service_record.parent.mkdir(parents=True, exist_ok=True)
        service_record.write_text('{"format":"scourge-service-state-v1"}\n')

        fixture.remove(variant)
        receipt = fixture.last_receipt()
        self.assertEqual(receipt["action"], "remove")
        self.assertEqual(receipt["status"], "ok")
        self.assertEqual(set(receipt["changed"]),
                         {entry["destination"] for entry in manifest["files"]})
        self.assertIsNone(fixture.installed(variant))
        self.assertFalse(service_record.exists(),
                         "the /service state record survived removal")
        for entry in manifest["files"]:
            self.assertFalse(fixture.destination(entry["destination"]).exists(),
                             f"{entry['destination']} survived removal")
        self.assert_data(data, "normal")
        self.assertNotIn(variant, [entry["id"] for entry in fixture.list()])

        calls_before = len(fixture.systemctl.calls())
        self.apply_bundle(fixture, variant)
        reinstall_calls = fixture.systemctl.calls()[calls_before:]
        self.assert_installed(fixture, variant)
        self.assert_off(fixture, variant, reinstall_calls)
        self.assert_data(data, "normal")
        self.assertEqual(fixture.last_receipt()["action"], "apply")

    def test_owner_apply_requires_h1_and_preserves_distinct_data(self) -> None:
        fixture = self.fixture("owner")
        variant = "airplay-owner-override"
        manifest = self.manifests[variant]
        normal = self.manifests["airplay"]
        self.assertNotEqual(manifest["id"], normal["id"])
        self.assertNotEqual(manifest["lineage"], normal["lineage"])
        self.assertNotEqual(manifest["services"][0]["unit"],
                            normal["services"][0]["unit"])
        self.assertNotEqual(manifest["data"][0]["path"],
                            normal["data"][0]["path"])
        data = self.seed_data(fixture, manifest["data"][0]["path"], "owner")

        plan = fixture.plan(self.bundles[variant], allow_unsigned=True)
        self.assertEqual(plan["id"], variant)
        owner = [warning for warning in plan["warnings"]
                 if warning["family"] == "airplay-owner-override"]
        self.assertEqual(len(owner), 1)
        self.assertEqual(owner[0]["severity"], "hard")
        self.assertTrue(owner[0]["h1"])
        hard = fixture.hard_warnings(plan)
        self.assertIn(owner[0]["id"], [warning["id"] for warning in hard])

        # Everything accepted except the boolean H1: this must be refused
        # before any file write, and the refusal names the owner warning.
        args = ["apply", str(self.bundles[variant]), "--approve",
                "--gates", str(fixture.gates), "--allow-unsigned"]
        for warning in hard:
            args.extend(["--accept-warning",
                         warning.get("code") or warning["id"]])
        refused = fixture.run(*args)
        self.assertNotEqual(refused.returncode, 0,
                            "apply accepted the owner bundle without --confirm-h1")
        self.assertIn("typed confirmation", refused.stderr)
        self.assertIn(owner[0]["id"], refused.stderr)
        self.assertIsNone(fixture.installed(variant))
        for entry in manifest["files"]:
            self.assertFalse(fixture.destination(entry["destination"]).exists(),
                             f"{entry['destination']} was written on refusal")
        self.assert_data(data, "owner")

        calls_before = len(fixture.systemctl.calls())
        fixture.apply(self.bundles[variant], allow_unsigned=True, plan=plan)
        apply_calls = fixture.systemctl.calls()[calls_before:]
        installed = self.assert_installed(fixture, variant)
        self.assertEqual(installed["lineage"],
                         "scourge.airplay.owner-override")
        self.assertEqual(installed["services"],
                         ["airplay-owner-override.service"])
        self.assert_off(fixture, variant, apply_calls)
        receipt = fixture.last_receipt()
        self.assertEqual(receipt["status"], "ok")
        self.assertEqual(receipt["action"], "apply")
        self.assertEqual(receipt["trust"], "unsigned")
        self.assertEqual(set(receipt["changed"]),
                         {entry["destination"] for entry in manifest["files"]})
        self.assertIn(owner[0]["id"], receipt["accepted_warning_ids"])
        self.assert_data(data, "owner")

        fixture.remove(variant)
        self.assertIsNone(fixture.installed(variant))
        for entry in manifest["files"]:
            self.assertFalse(fixture.destination(entry["destination"]).exists(),
                             f"{entry['destination']} survived removal")
        self.assert_data(data, "owner")

    def test_failed_apply_rolls_back_files_and_preserves_data(self) -> None:
        systemctl = FakeSystemctl(self.root / "fail-systemctl")
        original = systemctl.script.read_text(encoding="utf-8")
        patched = original.replace("  daemon-reload) ;;",
                                   "  daemon-reload) exit 1 ;;")
        self.assertNotEqual(original, patched,
                            "FakeSystemctl no longer has the daemon-reload arm")
        systemctl.script.write_text(patched, encoding="utf-8")

        fixture = self.fixture("failed", systemctl=systemctl)
        variant = "airplay"
        manifest = self.manifests[variant]
        data = self.seed_data(fixture, manifest["data"][0]["path"], "normal")
        plan = fixture.plan(self.bundles[variant], allow_unsigned=True)
        result = fixture.apply(self.bundles[variant], allow_unsigned=True,
                               plan=plan, expect_ok=False)
        self.assertIn("daemon-reload failed", result.stderr)

        receipt = fixture.last_receipt()
        self.assertEqual(receipt["status"], "failed")
        self.assertEqual(receipt["action"], "apply")
        self.assertEqual(set(receipt["rolled_back"]),
                         {entry["destination"] for entry in manifest["files"]})
        self.assertIsNone(fixture.installed(variant))
        for entry in manifest["files"]:
            self.assertFalse(fixture.destination(entry["destination"]).exists(),
                             f"{entry['destination']} was left by a failed apply")
        self.assert_data(data, "normal")


if __name__ == "__main__":
    unittest.main()
