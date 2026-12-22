#!/usr/bin/env python3
# SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
# SPDX-License-Identifier: AGPL-3.0-only
"""Adapter gate on the registry the real manager publishes.

The adapter gates normally run on a hand-written fixture registry. This test
runs the production adapter and the spike contract against the bytes an install
actually produces: it installs the Tweaks host, Reboot and Battery into a
disposable ``SCOURGE_ROOT``/``SCOURGE_FS_ROOT`` with the real manager (the flow
of ``packages/common/test_tweaks_platform_plan.py``, plus the Battery schema-2
bundle builder), then hands the published
``/rw_data/scourge/ui/registry.json`` + ``layout.json`` and the installed
``AppHomeScreen/qml_eco3.0`` tree to
``packages/scourge-ui/tests/adapter/test_adapter_qml.sh`` and
``packages/ui-adapter-spike/tests/test_adapter.sh``
(both ``SCOURGE_ADAPTER_REGISTRY`` mode).

No OEM QML is read or shipped. The stock component face the installed packages
import (``QText``, ``Q_ThemeImage``, ``QPopupAnimationItem``, ``QVerticalButton``,
``QHMI_ToggleButton``) is a first-party stub under
``packages/ui-adapter-spike/tests/real-registry/support/common``; the vendor
constants and singleton lookups are replaced with literals in the throwaway copy
only. SKIPs when the manager binaries or Qt 6 ``qmltestrunner`` are absent.
"""
from __future__ import annotations

import hashlib
import importlib.util
import json
import os
import re
import shutil
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

VM = Path(__file__).resolve().parent.parent
REPO = VM.parent.parent
sys.path.insert(0, str(VM))
from harness.package_manager import manager_binary_dir  # noqa: E402

GATE = REPO / "packages/ui-adapter-spike/tests/test_adapter.sh"
SUPPORT = REPO / "packages/ui-adapter-spike/tests/real-registry/support/common"
QML_ROOT = "app/share/AppHomeScreen/qml_eco3.0"
OEM_ROOT = "/app/share/AppHomeScreen/qml_eco3.0/"
PACKAGES = ("tweaks-core", "tweaks", "reboot", "power-telemetry", "battery")
TILES = ("tweaks", "battery", "reboot")
# Battery's page is the docs/25 contract page: requested/open()/close().
ALLOW_DRIVING = {"tweaks": True, "reboot": True, "battery": True}
BUILDERS = (
    "packages/tweaks-core/scripts/build_payload.sh",
    "packages/tweaks-host/scripts/build_payload.sh",
    "packages/reboot/scripts/build_payload.sh",
)
BATTERY_SRC = "packages/battery/src"
BATTERY_BUILDER = "packages/battery/package/build_bundle.py"
POWER_TELEMETRY_DIR = "packages/power-telemetry"
POWER_TELEMETRY_PAYLOAD_BUILDER = "packages/power-telemetry/scripts/build_payload.sh"
FALLBACK_RUNNER = "/usr/lib/qt6/bin/qmltestrunner"

# Vendor names the installed package QML binds. Replaced with literals in the
# throwaway copy; the stub components carry the rest (see SUPPORT).
VENDOR_CONSTANTS = {
    "ConstantModel.FONT_SIZE_15": "15",
    "ConstantModel.FONT_SIZE_18": "18",
    "ConstantModel.FONT_SIZE_21": "21",
    "ConstantModel.FONT_SIZE_24": "24",
    "ConstantModel.FONT_SIZE_27": "27",
    "ConstantModel.FONT_SIZE_39": "39",
    "ConstantModel.FONT_SIZE_42": "42",
    "ConstantModel.FONT_SIZE_44": "44",
    "ConstantModel.GENERAL_COLOR_BLACK": '"#000000"',
    "ConstantModel.GENERAL_COLOR_BLACK_HMC": '"#060a10"',
    "ConstantModel.GENERAL_COLOR_BRIGHT_GREY": '"#FAFAFA"',
    "ConstantModel.GENERAL_COLOR_BUTTON_GREY": '"#222222"',
    "ConstantModel.GENERAL_COLOR_FOCUS_GREY": '"#555555"',
    "ConstantModel.GENERAL_OPACITY_PERCENT_70": "0.7",
    "ConstantModel.APP_HOME_POPUP_WIDTH_MID": "720",
    "ConstantModel.APP_HOME_POPUP_1LINE_HEIGHT": "120",
    "ConstantModel.APP_HOME_POPUP_TEXT_LINE_SPACING": "48",
    "ConstantModel.APP_HOME_POPUP_BUTTON_HEIGHT": "84",
    "ConstantModel.SCREEN_WIDTH": "1280",
    "ConstantModel.MENU_BAR_Y": "90",
    # The Battery page reads isWideScr directly; the QML-only gate has no
    # context property for it and the fixture panel is wide.
    "AppHomeModel.isWideScr": "true",
    "TranslationsModel.STR_HOME_YES": '"Yes"',
    "TranslationsModel.STR_HOME_NO": '"No"',
    "TranslationsModel.STR_HOME_OK": '"OK"',
    "HomeThemeHelper.normalTextColor": '"#ffffff"',
    "HomeThemeHelper.disableTextColor": '"#888888"',
}
BEEP_CALL = re.compile(r"^[ \t]*QML_Handler\.qmlSendEvtKey\([^\n]*\)[ \t]*\n", re.M)
HMI_EVENT = re.compile(r"HMIEVENTS\.[A-Za-z0-9_]+")
DEFINE_MODEL = re.compile(r"defineModel\.[A-Za-z0-9_]+")


def qmltestrunner() -> str | None:
    candidate = os.environ.get("QMLTESTRUNNER") or shutil.which("qmltestrunner")
    if candidate and os.access(candidate, os.X_OK):
        return candidate
    return FALLBACK_RUNNER if os.access(FALLBACK_RUNNER, os.X_OK) else None


def load_plan_helpers():
    path = REPO / "packages/common/test_tweaks_platform_plan.py"
    spec = importlib.util.spec_from_file_location("tweaks_plan", path)
    module = importlib.util.module_from_spec(spec)
    assert spec.loader is not None
    spec.loader.exec_module(module)
    return module


def rewrite_vendor_face(text: str) -> str:
    """Apply the offline substitutions the other Qt gates use."""
    text = text.replace("import HMIEVENTS 1.0\n", "")
    text = text.replace("import AppHome_Enum 1.0\n", "")
    text = text.replace("import QtQuick 2.0", "import QtQuick 6.0")
    text = BEEP_CALL.sub("", text)
    text = HMI_EVENT.sub("0", text)
    text = DEFINE_MODEL.sub('""', text)
    # Longest names first: GENERAL_COLOR_BLACK is a prefix of
    # GENERAL_COLOR_BLACK_HMC and must not truncate it.
    for name in sorted(VENDOR_CONSTANTS, key=len, reverse=True):
        text = text.replace(name, VENDOR_CONSTANTS[name])
    return text


def stage(staged: Path, fs: Path, root: Path) -> dict:
    """Copy the published registry and installed QML into the gate layout."""
    installed = fs / QML_ROOT
    if not installed.is_dir():
        raise AssertionError(f"the manager installed no QML tree at {installed}")
    shutil.copytree(installed, staged / QML_ROOT)
    registry = root / "ui/registry.json"
    if not registry.is_file():
        raise AssertionError(f"the manager published no adapter registry: {registry}")
    layout = root / "ui/layout.json"
    if not layout.is_file():
        raise AssertionError(f"the manager published no adapter layout: {layout}")
    destination = staged / "rw_data/scourge/ui/registry.json"
    destination.parent.mkdir(parents=True, exist_ok=True)
    shutil.copyfile(registry, destination)
    shutil.copyfile(layout, staged / "rw_data/scourge/ui/layout.json")

    common = staged / QML_ROOT / "component/common"
    common.mkdir(parents=True, exist_ok=True)
    for source in sorted(SUPPORT.iterdir()):
        shutil.copyfile(source, common / source.name)
    for path in sorted((staged / QML_ROOT).rglob("*.qml")):
        path.write_text(rewrite_vendor_face(path.read_text(encoding="utf-8")),
                        encoding="utf-8")
    return json.loads(destination.read_text())


def build_battery_bundle(work: Path, fs: Path) -> Path:
    """Build the real Battery schema-2 bundle against a synthetic vendor pin."""
    vendor = fs / "usr/bin/dbus-send"
    vendor.parent.mkdir(parents=True, exist_ok=True)
    vendor.write_bytes(b"#!/bin/sh\n# synthetic vendor for the adapter fixture\nexit 0\n")
    vendor.chmod(0o755)
    pin = work / "battery-vendor-pins.json"
    pin.write_text(json.dumps({
        "schema": 1,
        "firmware": "fixture",
        "files": {
            "/usr/bin/dbus-send": {
                "sha256": hashlib.sha256(vendor.read_bytes()).hexdigest(),
                "size": vendor.stat().st_size,
                "mode": 0o755,
            }
        },
    }, indent=2) + "\n")
    subprocess.run(["make", "-C", str(REPO / BATTERY_SRC)], check=True,
                   stdout=subprocess.DEVNULL)
    bundle = work / "bundles/battery"
    subprocess.run([
        sys.executable, str(REPO / BATTERY_BUILDER), "--out", str(bundle),
        "--no-build", "--unsigned", "--vendor-pins", str(pin), "--force",
    ], check=True, stdout=subprocess.DEVNULL)
    return bundle


def build_power_telemetry_bundle(work: Path, fs: Path) -> Path:
    """Build the real power-telemetry schema-2 bundle against a synthetic vendor pin.

    Battery 2.0 requires the scourge.power-telemetry@1 capability, which this
    package provides. The payload is compiled from the package's own C source
    via its build script; the manifest hashes are refreshed to match the built
    bytes and the vendor-copy system change is pinned to a synthetic
    /usr/bin/dbus-send in the fixture fs root.
    """
    pkg = REPO / POWER_TELEMETRY_DIR
    subprocess.run(["sh", str(REPO / POWER_TELEMETRY_PAYLOAD_BUILDER)],
                   check=True, stdout=subprocess.DEVNULL)
    payload_dir = pkg / "out/usb/payload"

    vendor = fs / "usr/bin/dbus-send"
    vendor.parent.mkdir(parents=True, exist_ok=True)
    if not vendor.exists():
        vendor.write_bytes(
            b"#!/bin/sh\n# synthetic vendor for the adapter fixture\nexit 0\n")
        vendor.chmod(0o755)

    manifest = json.loads((pkg / "manifest.json").read_text())
    for entry in manifest["payload"]:
        source = payload_dir / entry["path"]
        entry["sha256"] = hashlib.sha256(source.read_bytes()).hexdigest()
        entry["size"] = source.stat().st_size
    for entry in manifest["files"]:
        source = payload_dir / entry["payload"]
        entry["sha256"] = hashlib.sha256(source.read_bytes()).hexdigest()
        entry["size"] = source.stat().st_size
    for change in manifest.get("system_changes", []):
        if change.get("kind") == "vendor-copy":
            source = fs / change["source"].lstrip("/")
            change["sha256"] = hashlib.sha256(source.read_bytes()).hexdigest()

    bundle = work / "bundles/power-telemetry"
    (bundle / "payload").mkdir(parents=True, exist_ok=True)
    for entry in manifest["files"]:
        source = payload_dir / entry["payload"]
        dest = bundle / "payload" / entry["payload"]
        dest.parent.mkdir(parents=True, exist_ok=True)
        shutil.copyfile(source, dest)
        dest.chmod(entry["mode"])
    (bundle / "manifest.json").write_text(json.dumps(manifest) + "\n")
    return bundle


class AdapterRealRegistryTest(unittest.TestCase):
    maxDiff = None

    def setUp(self):
        if manager_binary_dir() is None:
            raise unittest.SkipTest(
                "manager binaries are not built; run "
                "sh packages/manager/scripts/build.sh")
        if qmltestrunner() is None:
            raise unittest.SkipTest("qmltestrunner (Qt 6) is unavailable")
        if not shutil.which("make") or not shutil.which("cc"):
            raise unittest.SkipTest(
                "make/cc are needed to build the Reboot, Battery and power-telemetry daemons")
        if not shutil.which("readelf"):
            raise unittest.SkipTest(
                "readelf is needed for the Battery static-ELF gate")

    def test_adapter_consumes_the_manager_registry(self):
        helpers = load_plan_helpers()
        helpers.MANAGER = manager_binary_dir() / "scourge-pkg"
        work = Path(tempfile.mkdtemp(prefix="adapter-real-registry."))
        try:
            root, fs, staged = work / "root", work / "fs", work / "staged"
            state, bundles = root / "state", work / "bundles"
            fs.mkdir(parents=True)
            staged.mkdir()
            state.mkdir(parents=True)
            (root / "vehicle.json").write_text(
                '{"gear":"P","known":true,"age_ms":0}\n')
            (root / "ui").mkdir()
            (root / "ui/oem_layout.json").write_text(json.dumps({
                "pages": 3,
                "cells_per_page": 12,
                "occupied": [],
                "all_apps": True,
            }) + "\n")
            env = dict(os.environ)
            env.update({
                "SCOURGE_ROOT": str(root),
                "SCOURGE_FS_ROOT": str(fs),
                "SCOURGE_NO_SYSTEMD": "1",
                "SCOURGE_NO_REMOUNT": "1",
            })

            for builder in BUILDERS:
                build_env = dict(env)
                build_env["SKIP_PERSIST"] = "1"
                subprocess.run(["sh", str(REPO / builder)], check=True,
                               env=build_env, stdout=subprocess.DEVNULL)

            battery = build_battery_bundle(work, fs)
            power_telemetry = build_power_telemetry_bundle(work, fs)
            # Providers first: the Tweaks host needs tweaks-core's capability,
            # and Battery 2.0 needs power-telemetry's scourge.power-telemetry@1.
            custom = {"battery": battery, "power-telemetry": power_telemetry}
            for package in PACKAGES:
                bundle = custom.get(package) \
                    or helpers.build_bundle(package, bundles)
                helpers.apply(bundle, env)

            registry = json.loads((root / "ui/registry.json").read_text())
            layout = json.loads((root / "ui/layout.json").read_text())
            self.assert_registry(registry, fs)
            self.assert_layout(layout, registry)
            staged_registry = stage(staged, fs, root)
            self.assertEqual(staged_registry["revision"], registry["revision"])

            out = Path(os.environ.get(
                "SCOURGE_ADAPTER_OUT", "/tmp/opencode/adapter-real-registry"))
            production = self.run_production_gate(staged, out)
            self.assertEqual(production.returncode, 0,
                             production.stdout + production.stderr)
            self.assertIn("Totals:", production.stdout)
            self.assertIn("0 failed", production.stdout)
            for line in production.stdout.splitlines():
                if line.startswith(("PASS", "FAIL", "Totals")):
                    print(line)
            result = self.run_gate(staged, out)
            output = result.stdout + result.stderr
            print(f"PASS: registry schema={registry['schema']} "
                  f"revision={registry['revision']} "
                  f"tiles={[item['id'] for item in registry['manifests']]}")
            for line in output.splitlines():
                if line.startswith(("PASS", "FAIL", "Totals")):
                    print(line)
            self.assertIn("Totals:", output)
            self.assertIn("0 failed", output)
            self.assertNotIn("non-conforming QML path", output)
            self.assertNotIn("FAIL", output)
            self.assertEqual(result.returncode, 0, output)
        finally:
            shutil.rmtree(work, ignore_errors=True)

    def assert_registry(self, registry: dict, fs: Path) -> None:
        self.assertEqual(registry.get("schema"), 1)
        revision = registry.get("revision")
        self.assertIsInstance(revision, int)
        self.assertGreaterEqual(revision, 1)
        manifests = registry.get("manifests")
        self.assertIsInstance(manifests, list)
        self.assertEqual(len(manifests), len(TILES), manifests)
        self.assertEqual({item["id"] for item in manifests}, set(TILES))
        for item in manifests:
            entry = item["id"]
            self.assertTrue(item["tile_qml"].startswith(
                OEM_ROOT + "component/scourge-packages/"), item)
            self.assertTrue(item["page_qml"].startswith(
                OEM_ROOT + "HomeScreen/scourge-packages/"), item)
            self.assertTrue(item["tile_qml"].endswith("/Tile.qml"), item)
            self.assertTrue(item["page_qml"].endswith("/Page.qml"), item)
            self.assertIs(item["allow_driving"], ALLOW_DRIVING[entry], item)
            generation = item["qml_generation"]
            self.assertIsInstance(generation, int)
            self.assertGreaterEqual(generation, 1)
            for key in ("tile_qml", "page_qml", "icon"):
                target = fs / item[key].lstrip("/")
                self.assertTrue(target.is_file(), (entry, key, target))
            for key in ("tile_qml", "page_qml"):
                text = (fs / item[key].lstrip("/")).read_text()
                # The adapter refuses a generation the QML does not declare.
                self.assertIn(f"property int qmlGeneration: {generation}", text,
                              (entry, key, generation))

    def assert_layout(self, layout: dict, registry: dict) -> None:
        self.assertEqual(layout.get("schema"), 1)
        self.assertEqual(layout.get("revision"), registry.get("revision"))
        self.assertEqual(layout.get("pages"), 3)
        self.assertEqual(layout.get("cells_per_page"), 12)
        tiles = layout.get("tiles")
        self.assertIsInstance(tiles, list)
        self.assertEqual(len(tiles), len(TILES), tiles)
        self.assertEqual({tile["package"] for tile in tiles}, set(TILES))
        self.assertEqual([(tile["page"], tile["cell"]) for tile in tiles],
                         [(1, 0), (1, 1), (1, 2)])
        for tile in tiles:
            self.assertIs(tile["allow_driving"],
                          ALLOW_DRIVING[tile["package"]], tile)
            # layout.json carries package-relative paths; registry.json is the
            # authoritative normalized path the adapter loads.
            self.assertTrue(tile["tile_qml"].endswith("/Tile.qml"), tile)
            self.assertTrue(tile["page_qml"].endswith("/Page.qml"), tile)

    def run_production_gate(self, staged: Path,
                            out: Path) -> subprocess.CompletedProcess:
        out.mkdir(parents=True, exist_ok=True)
        env = dict(os.environ)
        env.update({
            "SCOURGE_ADAPTER_REGISTRY": str(staged),
            "SCOURGE_ADAPTER_OUT": str(out),
            "QMLTESTRUNNER": qmltestrunner(),
        })
        gate = REPO / "packages/scourge-ui/tests/adapter/test_adapter_qml.sh"
        return subprocess.run(["sh", str(gate)], text=True, capture_output=True,
                              env=env)

    def run_gate(self, staged: Path, out: Path) -> subprocess.CompletedProcess:
        out.mkdir(parents=True, exist_ok=True)
        env = dict(os.environ)
        env.update({
            "SCOURGE_ADAPTER_REGISTRY": str(staged),
            "SCOURGE_ADAPTER_OUT": str(out),
            "QMLTESTRUNNER": qmltestrunner(),
        })
        return subprocess.run(["sh", str(GATE)], text=True, capture_output=True,
                              env=env)


if __name__ == "__main__":
    unittest.main()
