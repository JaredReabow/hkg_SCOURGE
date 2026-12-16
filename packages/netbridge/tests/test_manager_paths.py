#!/usr/bin/env python3
# SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
# SPDX-License-Identifier: AGPL-3.0-only
"""Manager plan coverage for clean netbridge 0.1.4 install and 0.1.0/0.1.1 upgrades."""
from __future__ import annotations

import hashlib
import json
import shutil
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
REPO = ROOT.parents[1]
PAGE = (REPO / "packages/scourge-ui/artifacts/qml/AppHomeScreen/"
        "qml_eco3.0/HomeScreen/scourge-packages/netbridge/Page.qml")

sys.path.insert(0, str(REPO / "tools/vm"))
try:
    from harness.package_manager import make_gates
    from harness.package_manager import (
        BundleBuilder, FakeSystemctl, Fixture, ManagerUnavailable,
        require_manager_binary,
    )
except Exception as exc:  # pragma: no cover - import diagnostics
    raise SystemExit(f"cannot import package_manager harness: {exc}")


def build(args: tuple[str, ...] = ()) -> Path:
    copy = None
    proc = subprocess.run(
        ["sh", str(ROOT / "scripts/build_bundle.sh"), *args],
        capture_output=True, text=True,
    )
    if proc.returncode != 0:
        raise AssertionError(proc.stderr or proc.stdout)
    copy = ROOT / "out/bundle/netbridge"
    return copy


def sha(data: bytes) -> str:
    return hashlib.sha256(data).hexdigest()


class ManagerPathTests(unittest.TestCase):
    def setUp(self) -> None:
        try:
            require_manager_binary("scourge-pkg")
        except ManagerUnavailable:
            self.skipTest("manager binaries not built")
        self.tmp = tempfile.TemporaryDirectory(prefix="netbridge-paths-")
        self.root = Path(self.tmp.name)
        self.fresh = self.copy_bundle(())
        self.upgrade010 = self.copy_bundle(("--upgrade-0.1.0",))
        self.upgrade011 = self.copy_bundle(("--upgrade-0.1.1",))

    def tearDown(self) -> None:
        self.tmp.cleanup()

    def copy_bundle(self, args: tuple[str, ...]) -> Path:
        src = build(args)
        name = "fresh" if not args else "-".join(a.lstrip("-") for a in args)
        dst = self.root / name
        shutil.copytree(src, dst)
        return dst

    def fixture(self, name: str) -> Fixture:
        systemctl = FakeSystemctl(self.root / f"systemctl-{name}")
        fx = Fixture(self.root / name, systemctl=systemctl)
        make_gates(fx.gates, firmware="NE_E.EUR.S5W_L.001.001.260128")
        gate_doc = json.loads(fx.gates.read_text())
        gate_doc["limits"]["max_payload_file_bytes"] = 2 * 1024 * 1024
        fx.gates.write_text(json.dumps(gate_doc) + "\n")
        fx.parked()
        host_src = self.root / f"host-bundle-{name}"
        BundleBuilder(host_src, "networking").build()
        host_manifest_path = host_src / "manifest.json"
        host_manifest = json.loads(host_manifest_path.read_text())
        host_manifest["firmware"] = ["NE_E.EUR.S5W_L.001.001.260128"]
        host_manifest["relations"] = {
            "provides": [{"name": "ui.host.network", "version": 1}],
            "requires": [], "conflicts": [], "replaces": [],
        }
        host_manifest_path.write_text(json.dumps(host_manifest, indent=2) + "\n")
        host_plan = fx.plan(host_src, allow_unsigned=True)
        fx.apply(host_src, allow_unsigned=True, plan=host_plan)
        return fx

    def install_010_files(self, fx: Fixture, fresh: Path) -> None:
        manifest = json.loads((fresh / "manifest.json").read_text())
        for spec in manifest["files"]:
            dest = fx.destination(spec["destination"])
            if spec["payload"].endswith("Page.qml"):
                current = PAGE.read_text()
                old = current.replace(
                    "    // Package-owned default matches netbridge-daemon.service;"
                    " ports.json may\n"
                    "    // override it when local file reads are blocked in the"
                    " vendor Qt.\n"
                    "    property int httpPort: 8097",
                    "    property int httpPort: 0",
                )
                data = old.encode()
                assert sha(data) == (
                    "217c89dd9626d2cb7cdb384c358f51d29c8057293c5abdf55f5188c2e7e3f3e8")
            else:
                data = (fresh / "payload" / spec["payload"]).read_bytes()
            dest.parent.mkdir(parents=True, exist_ok=True)
            dest.write_bytes(data)

    def test_clean_install_plans_from_fresh_manifest(self) -> None:
        fx = self.fixture("clean")
        plan = fx.plan(self.fresh, allow_unsigned=True)
        self.assertEqual(plan["id"], "netbridge")
        self.assertEqual(plan["version"], "0.1.4")
        destinations = {entry["destination"] for entry in plan["files"]}
        self.assertEqual(len(destinations), 3, plan["files"])

    def test_010_upgrade_bundle_plans_over_deployed_files(self) -> None:
        fx = self.fixture("upgrade010")
        self.install_010_files(fx, self.fresh)
        plan = fx.plan(self.upgrade010, allow_unsigned=True)
        self.assertEqual(plan["version"], "0.1.4")
        page = [entry for entry in plan["files"]
                if entry["destination"].endswith("/netbridge/Page.qml")]
        self.assertEqual(len(page), 1, plan["files"])
        self.assertEqual(page[0]["expected"], "sha256:217c89dd9626")
        self.assertEqual(page[0]["result"],
                         "c09b115ecb5b72495b38842d044f7cacd914c76b060bc4956d7f4d0d7423201c")

    def test_011_upgrade_bundle_plans_over_deployed_files(self) -> None:
        fx = self.fixture("upgrade011")
        self.install_010_files(fx, self.fresh)
        # Put the 0.1.1 Page.qml (current artifact) in place; daemon and unit
        # from the fresh bundle are idempotent no-ops at the target bytes.
        manifest = json.loads((self.fresh / "manifest.json").read_text())
        for spec in manifest["files"]:
            dest = fx.destination(spec["destination"])
            if spec["payload"].endswith("Page.qml"):
                dest.write_bytes(PAGE.read_bytes())
        plan = fx.plan(self.upgrade011, allow_unsigned=True)
        self.assertEqual(plan["version"], "0.1.4")
        # The deployed 0.1.1 Page bytes equal the 0.1.4 target Page bytes, so
        # the Page must not appear as a mutation.
        page = [entry for entry in plan.get("files", [])
                if entry["destination"].endswith("/netbridge/Page.qml")]
        self.assertEqual(page, [], plan.get("files", []))

    def test_011_upgrade_bundle_refuses_unknown_daemon_hash(self) -> None:
        fx = self.fixture("refuse011")
        self.install_010_files(fx, self.fresh)
        manifest = json.loads((self.fresh / "manifest.json").read_text())
        for spec in manifest["files"]:
            dest = fx.destination(spec["destination"])
            if spec["payload"].endswith("Page.qml"):
                dest.write_bytes(PAGE.read_bytes())
            elif spec["payload"].endswith("netbridge_daemon"):
                dest.write_bytes(b"not the 0.1.1 daemon")
        with self.assertRaises(AssertionError):
            fx.plan(self.upgrade011, allow_unsigned=True)

    def test_fresh_bundle_refuses_existing_010_files(self) -> None:
        fx = self.fixture("refuse")
        self.install_010_files(fx, self.fresh)
        with self.assertRaises(AssertionError):
            fx.plan(self.fresh, allow_unsigned=True)


if __name__ == "__main__":
    unittest.main(verbosity=2)
