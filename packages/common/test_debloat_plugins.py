#!/usr/bin/env python3
# SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
# SPDX-License-Identifier: AGPL-3.0-only
"""Host tests for the seven persistent, Tweaks-toggleable debloat plugins.

Synthetic fixture files only. The Mode V VM scenario exercises the same
helpers under vendor systemd 225 against the vendor rootfs; no OEM content is
stored in the repository.
"""
from __future__ import annotations

import hashlib
import json
import os
import shutil
import stat
import subprocess
import sys
import tempfile
import time
import unittest
import urllib.error
import urllib.request
from pathlib import Path

REPO = Path(__file__).resolve().parents[2]
TMP_ROOT = Path("/tmp/opencode") if Path("/tmp/opencode").is_dir() else None
PLUGINS = [
    ("preload", "tweaks-debloat-preload",
     "debloat.preload.enabled", "Tweak: Debloat - preload", 10),
    ("dlt-throttle", "tweaks-debloat-dlt-throttle",
     "debloat.dlt-throttle.enabled", "Tweak: Debloat - dlt-throttle", 20),
    ("home-qml", "tweaks-debloat-home-qml",
     "debloat.home-qml.enabled", "Tweak: Debloat - home-qml", 30),
    ("plugin-trim", "tweaks-debloat-plugin-trim",
     "debloat.plugin-trim.enabled", "Tweak: Debloat - plugin-trim", 40),
    ("smack-cache", "tweaks-debloat-smack-cache",
     "debloat.smack-cache.enabled", "Tweak: Debloat - smack-cache", 50),
    ("ui-gate", "tweaks-debloat-ui-gate",
     "debloat.ui-gate.enabled", "Tweak: Debloat - ui-gate", 60),
    ("systemd-tune", "tweaks-debloat-systemd-tune",
     "debloat.systemd-tune.enabled", "Tweak: Debloat - systemd-tune", 70),
]
CORE = REPO / "packages/tweaks-core"
# Optional local vendor-rootfs fixture for generator hash-gate success cases;
# the Mode V scenario exercises the real six generators without a host path.
_VENDOR_ROOT = os.environ.get("IONIQ_ROOTFS") or os.environ.get("SCOURGE_ROOTFS")
GEN_SRC = (Path(_VENDOR_ROOT) / "lib/systemd/system-generators"
           if _VENDOR_ROOT else Path())
GENERATORS = [
    "systemd-dbus1-generator", "systemd-debug-generator",
    "systemd-gpt-auto-generator", "systemd-hibernate-resume-generator",
    "systemd-rc-local-generator", "systemd-system-update-generator",
]
PLUGIN_SPECS = [
    "/app/plugins/CCSSportsWidget/CCSSportsWidget.pluginspec",
    "/app/plugins/DriverTalkWidget/DriverTalkWidget.pluginspec",
    "/app/plugins/PHEVVehicleOSDWidget/PHEVVehicleOSDWidget.pluginspec",
    "/app/plugins/WorldCupWidget/WorldCupWidget.pluginspec",
    "/app/plugins/OlympicsWidget/OlympicsWidget.pluginspec",
    "/app/plugins/NModeAwWidget/NModeAwWidget.pluginspec",
]
GATED_UNITS = [
    "busybox-syslog.service", "busybox-klogd.service", "MediaBrowser.service",
]
TUNE_HIGH_UNITS = [
    "dbus.service", "pas-daemon.service",
    "dbus-com.lge.car.micom.service", "Dbuslaunch.service",
    "ApplicationLauncher.service",
]
TUNE_LOW_UNITS = ["dlt.service", "dlt-system.service"]
SYSTEMD_TUNE_UNITS = TUNE_HIGH_UNITS + TUNE_LOW_UNITS
UNTOUCHED_CRITICAL_UNITS = [
    "sinon.service", "watchdogd.service", "usb-automount.service",
    "connman.service", "iptables-manager.service", "carplay_iAP2.service",
    "carplay_mdnsd.service", "CryptoService.service", "auditd.service",
    "mof.service", "AudioManager.service", "smack.mount", "smack.service",
    "smack-setup.service", "dbus.socket", "mediamanager.service",
    "credman.service", "vbtd.service", "nua.service",
]


def sha256_bytes(data: bytes) -> str:
    return hashlib.sha256(data).hexdigest()


def sha_file(path: Path) -> str:
    return sha256_bytes(path.read_bytes())


def stage_packages(root: Path) -> None:
    """Install helper assets and descriptor files into a disposable root."""
    core_lib = CORE / "lib" / "debloat-lib.sh"
    target = root / "app/share/scourge/packages/tweaks-core/lib/debloat-lib.sh"
    target.parent.mkdir(parents=True, exist_ok=True)
    shutil.copyfile(core_lib, target)
    target.chmod(0o644)
    for _short, package, _cid, _title, _order in PLUGINS:
        pkg = REPO / "packages" / package
        manifest = json.loads((pkg / "manifest.json").read_text())
        for entry in manifest["files"]:
            payload = entry["payload"]
            source = pkg / payload
            if not source.is_file():
                raise AssertionError(f"missing source {source}")
            destination = root / entry["destination"].lstrip("/")
            destination.parent.mkdir(parents=True, exist_ok=True)
            shutil.copyfile(source, destination)
            destination.chmod(entry["mode"] & 0o777)


class Fixture:
    def __init__(self, tmp: Path) -> None:
        self.tmp = tmp
        self.root = tmp / "fs"
        self.root.mkdir()
        stage_packages(self.root)
        self.originals: dict[str, tuple[bytes, int, bytes | None]] = {}
        self.xattrs: dict[str, dict[str, bytes]] = {}
        self.dirs_before: set[str] = set()
        self.setup_files()

    def put(self, rel: str, data: bytes | str, mode: int = 0o644,
            xattr: bytes | None = None) -> Path:
        path = self.root / rel.lstrip("/")
        path.parent.mkdir(parents=True, exist_ok=True)
        raw = data.encode() if isinstance(data, str) else data
        path.write_bytes(raw)
        path.chmod(mode)
        if xattr is not None:
            os.setxattr(path, b"user.debloat_test", xattr)
        self.originals[rel] = (raw, mode, xattr)
        return path

    def setup_files(self) -> None:
        self.put("/app/bin/AppLauncher.sh",
                 "#!/bin/bash\nexport QV4_MM_MAX_CHUNK_SIZE=16384\n"
                 "export LD_LIBRARY_PATH=/app/lib:/navi/navi/Lib\n"
                 "export QV4_NO_SSA=1\nexport QV4_FORCE_INTERPRETER=1\n"
                 "/app/bin/AppLauncher 3&\n", 0o755, b"launcher-label")
        self.put("/rw_data/dlt/dlt.conf",
                 "LoggingMode = 1\nContextLogLevel = 4\n"
                 "ForceContextLogLevelAndTraceStatus = 0\n"
                 "OtherKey = keep-this-line\n", 0o640, b"dlt-label")
        self.put("/app/share/AppHomeScreen/qml_eco3.0/HomeScreen/"
                 "QHMI_HomeScreenMain_Advanced.qml",
                 "import QtQuick 2.0\nItem {\n    Flickable {\n"
                 "        displayMarginBeginning: "
                 "homepage.width*(totalPagesNormalMode + 1)\n"
                 "        Loader {\n"
                 "//                asynchronous: AppHomeModel."
                 "currentHomeAdvancedPageIdx == index || index == 0 ? "
                 "false : true;\n"
                 "        }\n    }\n"
                 "    function goHistorypage() {\n"
                 "        homepage.positionViewAtIndex(2,ListView.Beginning)\n"
                 "    }\n}\n", 0o644, b"qml-label")
        self.put("/app/share/AppHomeScreen/qml_eco3.0/HomeScreen/"
                 "Screen_HomeScreen_Widget_Advanced.qml",
                 "import QtQuick 2.0\nItem {\n"
                 "    Loader {\n        id: loadMap\n    }\n"
                 "    Loader {\n        id: load\n    }\n"
                 "    Loader {\n        id: evLoader\n    }\n"
                 "    Loader {\n        id: loaderAvwidget\n    }\n}\n",
                 0o640, b"widget-label")
        for index, rel in enumerate(PLUGIN_SPECS):
            self.put(rel, f"<spec index=\"{index}\">vendor</spec>\n",
                     0o755 if index % 2 == 0 else 0o644,
                     b"spec-label" if index == 0 else None)
        # A pre-existing foreign drop-in directory/file must never be removed.
        self.put("/etc/systemd/system/connman.service.d/"
                 "60-scourge-nodevice.conf", "# foreign package drop-in\n",
                 0o644)
        if GEN_SRC.is_dir():
            for gen in GENERATORS:
                source = GEN_SRC / gen
                if source.is_file():
                    self.put(f"/lib/systemd/system-generators/{gen}",
                             source.read_bytes(), 0o755)
        for path, dirs, _files in os.walk(self.root):
            for name in dirs:
                rel = "/" + str(Path(path, name).relative_to(self.root))
                self.dirs_before.add(rel)

    def env(self) -> dict[str, str]:
        env = os.environ.copy()
        env.update({
            "DEBLOAT_ROOT": str(self.root),
            "DEBLOAT_STATE_DIR": str(self.root / "rw_data/tweaks/debloat"),
            "DEBLOAT_LIB": str(
                self.root / "app/share/scourge/packages/tweaks-core/lib/"
                "debloat-lib.sh"),
            "DEBLOAT_SYSTEMCTL": "/bin/true",
        })
        return env

    def helper(self, package: str, action: str) -> subprocess.CompletedProcess:
        helper = (self.root / "app/share/scourge/packages" / package /
                  "bin/debloat-apply.sh")
        return subprocess.run(["sh", str(helper), action], env=self.env(),
                              text=True, capture_output=True, timeout=60)

    def path(self, rel: str) -> Path:
        return self.root / rel.lstrip("/")

    def check(self, condition: bool, message: str) -> None:
        if not condition:
            raise AssertionError(message)

    def assert_original(self, rel: str) -> None:
        raw, mode, xattr = self.originals[rel]
        path = self.path(rel)
        self.check(path.is_file(), rel)
        self.check(path.read_bytes() == raw, f"bytes differ: {rel}")
        self.check(stat.S_IMODE(path.stat().st_mode) == mode,
                   f"mode differs: {rel}")
        self.check(path.stat().st_uid == 0 and path.stat().st_gid == 0,
                   f"ownership differs: {rel}")
        if xattr is not None:
            self.check(os.getxattr(path, b"user.debloat_test") == xattr,
                       f"xattr differs: {rel}")

    def assert_all_originals(self) -> None:
        for rel in self.originals:
            self.assert_original(rel)

    def snapshot_state(self) -> dict[str, bytes]:
        snapshot: dict[str, bytes] = {}
        for rel in self.originals:
            path = self.path(rel)
            entry = [str(stat.S_IMODE(path.stat().st_mode)).encode(),
                     path.read_bytes()]
            for name in os.listxattr(path):
                if name == "user.debloat_test":
                    entry.append(name.encode() + b"=" +
                                 os.getxattr(path, name.encode()))
            snapshot[rel] = b"\0".join(entry)
        return snapshot


class ManifestAndDescriptorTests(unittest.TestCase):
    def test_preload_schedule_merges_reorder_and_a2_deferral(self) -> None:
        default = json.loads((REPO / "packages/tweaks-debloat-preload/tests/"
                              "fixtures/applaunch-default.json").read_text())
        candidate = json.loads(
            (REPO / "packages/tweaks-debloat-preload/tests/fixtures/"
             "tier1-ioniq5-config.json").read_text())
        desired = json.loads((REPO / "packages/tweaks-debloat-preload/"
                              "config/applaunch-config.json").read_text())
        removed = {"AppNavi", "AppEURadio", "AppMediaPlayer",
                   "AppStandbyClock"}
        base_entries = {e["appName"]: e for group in default.values()
                        for e in group}
        cand_entries = {e["appName"]: e for group in candidate.values()
                        for e in group}
        self.assertEqual(set(base_entries), set(cand_entries))
        self.assertEqual(sum(len(v) for v in candidate.values()), 33)
        self.assertEqual(set(desired), {str(i) for i in range(8)})
        kept = []
        for key in sorted(candidate, key=lambda value: int(value)):
            expected = [e for e in candidate[key]
                        if e["appName"] not in removed]
            self.assertEqual(desired[key], expected, key)
            kept.extend(e["appName"] for e in expected)
        self.assertEqual(len(kept), 29)
        self.assertEqual(len(set(kept)), 29)
        self.assertEqual(set(kept), set(base_entries) - removed)
        for entry in (e for group in desired.values() for e in group):
            self.assertEqual(entry.get("dependAppName"),
                             base_entries[entry["appName"]].get("dependAppName"))
        self.assertIn("AppHomeScreen",
                      [e["appName"] for e in desired["1"]])
        self.assertIn("UserProfileManager",
                      [e["appName"] for e in desired["1"]])
        self.assertIn("AppProjection",
                      [e["appName"] for e in desired["7"]])

    def test_all_plugins_manifest_and_control_contract(self) -> None:
        for short, package, control_id, title, order in PLUGINS:
            with self.subTest(package=package):
                pkg = REPO / "packages" / package
                manifest = json.loads((pkg / "manifest.json").read_text())
                self.assertEqual(manifest["schema"], 2)
                self.assertEqual(manifest["id"], package)
                self.assertEqual(manifest["class"], "mod")
                self.assertEqual(manifest["scope"], "system")
                self.assertEqual(manifest["lineage"], f"scourge.{package}")
                self.assertTrue(manifest["removable"])
                self.assertTrue(manifest["requires_reboot"])
                self.assertEqual(manifest["system_changes"], [])
                self.assertEqual(manifest["data"],
                                 [{"path": f"/rw_data/scourge/packages/{package}",
                                   "purge_on_remove": False}])
                requires = {r["name"]: r["version"]
                            for r in manifest["relations"]["requires"]}
                self.assertEqual(requires,
                                 {"ui.host.tweaks": 1, "tweaks.core": 1})
                desc = manifest["ui"]["contributions"]
                self.assertEqual(len(desc), 1)
                self.assertEqual(desc[0], json.loads(
                    (pkg / "ui" / "contributions.json").read_text()))
                self.assertEqual(desc[0]["package"], package)
                self.assertEqual(desc[0]["host"], "tweaks")
                self.assertEqual(desc[0]["host_abi"], "ui.host.tweaks@1")
                controls = desc[0]["controls"]
                self.assertEqual(len(controls), 1)
                control = controls[0]
                self.assertEqual(control["id"], control_id)
                self.assertEqual(control["kind"], "toggle")
                self.assertEqual(control["title"], title)
                self.assertEqual(control["group"], "Debloat")
                self.assertEqual(control["order"], order)
                self.assertIs(control["default"],
                              package != "tweaks-debloat-systemd-tune")
                self.assertIs(control["allow_driving"], True)
                self.assertEqual(control["apply"],
                                 {"kind": "http", "service": "tweaks-core"})
                # Every payload pin matches the source bytes.
                for entry in manifest["files"]:
                    source = pkg / entry["payload"]
                    self.assertTrue(source.is_file(), source)
                    self.assertEqual(entry["sha256"], sha_file(source),
                                     entry["payload"])
                    self.assertEqual(entry["size"],
                                     source.stat().st_size, entry["payload"])
                    self.assertEqual(entry["prior"], {"kind": "absent"})

    def test_host_group_order_includes_debloat(self) -> None:
        page = (REPO / "packages/tweaks-host/artifacts/qml/AppHomeScreen/"
                "qml_eco3.0/HomeScreen/scourge-packages/tweaks/Page.qml")
        text = page.read_text()
        self.assertIn('"Debloat"', text)
        line = next(l for l in text.splitlines() if "property var groupOrder" in l)
        self.assertIn("Debloat", line + text[text.index(line) + len(line):][:200])


class HelperExactnessTests(unittest.TestCase):
    def setUp(self) -> None:
        self._tmp = tempfile.TemporaryDirectory(
            prefix="debloat-plugin-test-", dir=TMP_ROOT)
        self.fx = Fixture(Path(self._tmp.name))

    def tearDown(self) -> None:
        self._tmp.cleanup()

    def test_all_helpers_enable_disable_exact_restore(self) -> None:
        fx = self.fx
        for short, package, _cid, _title, _order in PLUGINS:
            result = fx.helper(package, "enable")
            self.assertEqual(result.returncode, 0,
                             f"{package}: {result.stdout} {result.stderr}")
        # preload
        self.assertIn("SCOURGE_DEBLOAT_APPLAUNCHER_WRAPPER",
                      fx.path("/app/bin/AppLauncher.sh").read_text())
        self.assertEqual(
            fx.path("/rw_data/applaunch-config.json").read_bytes(),
            (REPO / "packages/tweaks-debloat-preload/config/"
             "applaunch-config.json").read_bytes())
        self.assertEqual(os.getxattr(fx.path("/app/bin/AppLauncher.sh"),
                                     b"user.debloat_test"), b"launcher-label")
        # dlt throttle
        dlt = fx.path("/rw_data/dlt/dlt.conf").read_text()
        self.assertIn("ContextLogLevel = 2\n", dlt)
        self.assertIn("ForceContextLogLevelAndTraceStatus = 1\n", dlt)
        self.assertIn("LoggingMode = 0\n", dlt)
        self.assertIn("OtherKey = keep-this-line\n", dlt)
        self.assertEqual(os.getxattr(fx.path("/rw_data/dlt/dlt.conf"),
                                     b"user.debloat_test"), b"dlt-label")
        # home QML
        main = fx.path("/app/share/AppHomeScreen/qml_eco3.0/HomeScreen/"
                       "QHMI_HomeScreenMain_Advanced.qml").read_text()
        self.assertIn("displayMarginBeginning: 0", main)
        self.assertIn("asynchronous: (index !== 0 && "
                      "AppHomeModel.currentHomeAdvancedPageIdx !== index)",
                      main)
        self.assertIn("SCOURGE_DEBLOAT_HOME_QML_MARKER", main)
        widget = fx.path("/app/share/AppHomeScreen/qml_eco3.0/HomeScreen/"
                         "Screen_HomeScreen_Widget_Advanced.qml").read_text()
        self.assertEqual(widget.count("asynchronous: true"), 4)
        self.assertIn("SCOURGE_DEBLOAT_HOME_QML_MARKER", widget)
        self.assertEqual(stat.S_IMODE(fx.path(
            "/app/share/AppHomeScreen/qml_eco3.0/HomeScreen/"
            "Screen_HomeScreen_Widget_Advanced.qml").stat().st_mode), 0o640)
        # plugin trim
        for rel in PLUGIN_SPECS:
            self.assertEqual(fx.path(rel).stat().st_size, 0, rel)
        # smack cache drop-in
        dropin = fx.path("/etc/systemd/system/smack-setup.service.d/"
                         "zz-scourge-smack-cache.conf")
        self.assertTrue(dropin.is_file())
        self.assertIn("tweaks-debloat-smack-cache/bin/smack-cache.sh",
                      dropin.read_text())
        # ui gate dropins only for the three safe background units
        for unit in GATED_UNITS:
            target = fx.path(f"/etc/systemd/system/{unit}.d/"
                             "zz-scourge-ui-gate.conf")
            self.assertTrue(target.is_file(), unit)
            self.assertIn("fastboot-ui-ready.service", target.read_text())
        for unit in UNTOUCHED_CRITICAL_UNITS:
            self.assertFalse(fx.path(f"/etc/systemd/system/{unit}.d/"
                                     "zz-scourge-ui-gate.conf").exists(), unit)
        # systemd tune dropins are additive priority-only; never override
        # DefaultDependencies/ordering or touch critical/watch units.
        for unit in SYSTEMD_TUNE_UNITS:
            target = fx.path(f"/etc/systemd/system/{unit}.d/"
                             "zz-scourge-systemd-tune.conf")
            self.assertTrue(target.is_file(), unit)
            text = target.read_text()
            self.assertNotIn("DefaultDependencies", text, unit)
            self.assertNotIn("fastboot-ui-ready", text, unit)
            if unit in TUNE_LOW_UNITS:
                self.assertIn("Nice=15", text)
                self.assertNotIn("After=", text)
                self.assertNotIn("Wants=", text)
            else:
                self.assertIn("Nice=-10", text)
                self.assertNotIn("After=", text)
                self.assertNotIn("Wants=", text)
        for unit in UNTOUCHED_CRITICAL_UNITS:
            self.assertFalse(fx.path(f"/etc/systemd/system/{unit}.d/"
                                     "zz-scourge-systemd-tune.conf").exists(), unit)
        foreign = fx.path("/etc/systemd/system/connman.service.d/"
                          "60-scourge-nodevice.conf")
        self.assertTrue(foreign.is_file())
        if GEN_SRC.is_dir():
            for gen in GENERATORS:
                path = fx.path(f"/lib/systemd/system-generators/{gen}")
                if f"/lib/systemd/system-generators/{gen}" in fx.originals:
                    self.assertIn("exit 0", path.read_text())
                    self.assertEqual(stat.S_IMODE(path.stat().st_mode), 0o755)

        # Each helper stores its runtime restore copy before marking applied.
        for short, _package, _cid, _title, _order in PLUGINS:
            state = fx.path(f"/rw_data/tweaks/debloat/{short}")
            self.assertTrue((state / "apply.sh").is_file(), short)
            self.assertTrue((state / "applied").is_file(), short)

        # Repeated enable is idempotent.
        for _short, package, _cid, _title, _order in PLUGINS:
            result = fx.helper(package, "enable")
            self.assertEqual(result.returncode, 0,
                             f"{package}: {result.stdout} {result.stderr}")

        # Disable restores every exact original and removes created files.
        for _short, package, _cid, _title, _order in PLUGINS:
            result = fx.helper(package, "disable")
            self.assertEqual(result.returncode, 0,
                             f"{package}: {result.stdout} {result.stderr}")
        fx.assert_all_originals()
        self.assertFalse(fx.path("/rw_data/applaunch-config.json").exists())
        self.assertFalse(fx.path("/etc/systemd/system/smack-setup.service.d"
                                ).exists())
        for unit in GATED_UNITS + SYSTEMD_TUNE_UNITS:
            self.assertFalse(fx.path(f"/etc/systemd/system/{unit}.d").exists(),
                             unit)
        self.assertTrue(fx.path("/etc/systemd/system/connman.service.d"
                                ).is_dir())
        self.assertTrue(foreign.is_file())
        # All state dirs contain no snapshots or applied markers.
        for _short, package, _cid, _title, _order in PLUGINS:
            short = package.removeprefix("tweaks-debloat-")
            state = fx.path(f"/rw_data/tweaks/debloat/{short}")
            self.assertFalse((state / "snap").exists())
            self.assertFalse((state / "applied").exists())

    def test_enable_after_disable_reapplies(self) -> None:
        fx = self.fx
        preload = "tweaks-debloat-preload"
        self.assertEqual(fx.helper(preload, "enable").returncode, 0)
        self.assertEqual(fx.helper(preload, "disable").returncode, 0)
        self.assertEqual(fx.helper(preload, "enable").returncode, 0)
        self.assertIn("SCOURGE_DEBLOAT_APPLAUNCHER_WRAPPER",
                      fx.path("/app/bin/AppLauncher.sh").read_text())
        self.assertEqual(fx.helper(preload, "disable").returncode, 0)
        fx.assert_original("/app/bin/AppLauncher.sh")

    def test_preexisting_prior_applaunch_config_and_dirs_restored(self) -> None:
        fx = self.fx
        prior = b'{"0":[{"appName":"Owner"}],"note":"keep"}\n'
        path = fx.put("/rw_data/applaunch-config.json", prior, 0o600,
                      b"owner-config")
        self.assertEqual(fx.helper("tweaks-debloat-preload", "enable").returncode, 0)
        self.assertNotEqual(path.read_bytes(), prior)
        self.assertEqual(fx.helper("tweaks-debloat-preload", "disable").returncode, 0)
        fx.assert_original("/rw_data/applaunch-config.json")
        self.assertFalse((fx.root / "rw_data/tweaks/debloat/preload/applied"
                          ).exists())

    def test_failed_restore_preserves_dirs_for_retry(self) -> None:
        fx = self.fx
        package = "tweaks-debloat-ui-gate"
        self.assertEqual(fx.helper(package, "enable").returncode, 0)
        dropin = fx.path("/etc/systemd/system/MediaBrowser.service.d/"
                         "zz-scourge-ui-gate.conf")
        original = dropin.read_bytes()
        dropin.write_text("unexpected bytes\n")
        first = fx.helper(package, "disable")
        self.assertNotEqual(first.returncode, 0)
        # The snapshot and the created-directory list survive the failure so
        # the retry can still remove MediaBrowser.service.d exactly.
        state = fx.path("/rw_data/tweaks/debloat/ui-gate")
        self.assertTrue((state / "dirs").is_file())
        self.assertTrue((state / "applied").is_file())
        dropin.write_bytes(original)
        second = fx.helper(package, "disable")
        self.assertEqual(second.returncode, 0,
                         f"{second.stdout} {second.stderr}")
        self.assertFalse(fx.path("/etc/systemd/system/"
                                 "MediaBrowser.service.d").exists())
        self.assertFalse((state / "snap").exists())
        self.assertFalse((fx.root / "rw_data/tweaks/debloat/"
                          ".created-dirs").exists())
        fx.assert_all_originals()

    def test_generator_hash_gate_rejects_unknown_bytes(self) -> None:
        fx = self.fx
        target = fx.path("/lib/systemd/system-generators/"
                         "systemd-debug-generator")
        target.parent.mkdir(parents=True, exist_ok=True)
        bad = b"not a pinned vendor generator\n"
        target.write_bytes(bad)
        target.chmod(0o755)
        fx.originals["/lib/systemd/system-generators/systemd-debug-generator"] = (
            bad, 0o755, None)
        result = fx.helper("tweaks-debloat-systemd-tune", "enable")
        self.assertNotEqual(result.returncode, 0)
        self.assertEqual(target.read_bytes(), bad)
        for unit in SYSTEMD_TUNE_UNITS + GATED_UNITS:
            self.assertFalse(fx.path(
                f"/etc/systemd/system/{unit}.d/zz-scourge-systemd-tune.conf"
            ).exists())
        self.assertFalse((fx.root / "rw_data/tweaks/debloat/systemd-tune/"
                          "applied").exists())

    def test_home_qml_optional_ioniqapp_and_confirm_cadence(self) -> None:
        fx = self.fx
        qi = fx.put("/rw_data/ioniqapp/qml/QHMI_HomeScreenMain_Advanced.qml",
                    fx.path("/app/share/AppHomeScreen/qml_eco3.0/HomeScreen/"
                            "QHMI_HomeScreenMain_Advanced.qml").read_text(),
                    0o644)
        confirm = fx.put("/rw_data/ioniqapp/qml/"
                         "Screen_AppStandbyClock_Confirm.qml",
                         "Timer { interval: 150 }\n"
                         "function f(ticks){ if (ticks === 10 || "
                         "ticks === 16 || ticks === 22 || ticks === 30) {} "
                         "if (ticks >= 34) {} }\n", 0o644)
        self.assertEqual(fx.helper("tweaks-debloat-home-qml", "enable").returncode, 0)
        self.assertIn("SCOURGE_DEBLOAT_HOME_QML_MARKER",
                      qi.read_text())
        self.assertIn("interval: 50", confirm.read_text())
        self.assertIn("(ticks >= 7 && ticks % 2 === 0)", confirm.read_text())
        self.assertIn("ticks >= 90", confirm.read_text())
        self.assertEqual(fx.helper("tweaks-debloat-home-qml", "disable").returncode, 0)
        fx.assert_original("/rw_data/ioniqapp/qml/QHMI_HomeScreenMain_Advanced.qml")
        fx.assert_original("/rw_data/ioniqapp/qml/Screen_AppStandbyClock_Confirm.qml")


    def test_upgrade_changed_payload_reapplies(self) -> None:
        fx = self.fx
        package = "tweaks-debloat-preload"
        self.assertEqual(fx.helper(package, "enable").returncode, 0)
        config_target = fx.path("/rw_data/applaunch-config.json")
        first = config_target.read_bytes()
        # Simulate a package upgrade: the installed payload changes on disk.
        staged = (fx.root / "app/share/scourge/packages" / package /
                  "config/applaunch-config.json")
        staged.write_bytes(staged.read_bytes() + b"\n")
        self.assertEqual(fx.helper(package, "enable").returncode, 0)
        # The changed payload must be re-applied, not certified as current.
        self.assertEqual(config_target.read_bytes(), staged.read_bytes())
        self.assertNotEqual(config_target.read_bytes(), first)
        self.assertIn("SCOURGE_DEBLOAT_APPLAUNCHER_WRAPPER",
                      fx.path("/app/bin/AppLauncher.sh").read_text())
        state = fx.path("/rw_data/tweaks/debloat/preload")
        self.assertTrue((state / "applied").is_file())
        self.assertTrue((state / "payload").is_file())
        # An unchanged payload is a fast no-op.
        self.assertEqual(fx.helper(package, "enable").returncode, 0)
        log = fx.path("/log_data/debloat-preload.log").read_text()
        self.assertIn("already applied", log)
        # Disable still restores the exact pre-first-enable originals.
        self.assertEqual(fx.helper(package, "disable").returncode, 0)
        self.assertFalse(config_target.exists())
        fx.assert_original("/app/bin/AppLauncher.sh")
        self.assertFalse((state / "applied").exists())
        self.assertFalse((state / "payload").exists())

    def test_partial_apply_retry_repairs_before_certifying(self) -> None:
        fx = self.fx
        package = "tweaks-debloat-preload"
        self.assertEqual(fx.helper(package, "enable").returncode, 0)
        wrapper = fx.path("/app/bin/AppLauncher.sh")
        config = fx.path("/rw_data/applaunch-config.json")
        # Simulate an interrupted mark: bytes applied, the plugin-level and
        # per-file markers never written, and target metadata drifted after.
        state = fx.path("/rw_data/tweaks/debloat/preload")
        (state / "applied").unlink()
        (state / "payload").unlink(missing_ok=True)
        for key in ("applaunch-config", "applauncher-wrapper"):
            (state / "snap" / f"{key}.applied").unlink(missing_ok=True)
        wrapper.chmod(0o700)
        os.removexattr(wrapper, "user.debloat_test")
        config.chmod(0o600)
        # The retry must repair mode/uid/gid and xattrs before certifying.
        self.assertEqual(fx.helper(package, "enable").returncode, 0)
        self.assertEqual(stat.S_IMODE(wrapper.stat().st_mode), 0o755)
        self.assertEqual(wrapper.stat().st_uid, 0)
        self.assertEqual(wrapper.stat().st_gid, 0)
        self.assertEqual(os.getxattr(wrapper, "user.debloat_test"),
                         b"launcher-label")
        self.assertEqual(stat.S_IMODE(config.stat().st_mode), 0o644)
        self.assertEqual(config.stat().st_uid, 0)
        self.assertEqual(config.stat().st_gid, 0)
        for key in ("applaunch-config", "applauncher-wrapper"):
            self.assertTrue((state / "snap" / f"{key}.applied").is_file(), key)
        self.assertTrue((state / "applied").is_file())
        self.assertTrue((state / "payload").is_file())
        self.assertEqual(fx.helper(package, "disable").returncode, 0)
        fx.assert_original("/app/bin/AppLauncher.sh")
        self.assertFalse(config.exists())

    def test_restore_rejects_unverified_ownership(self) -> None:
        fx = self.fx
        package = "tweaks-debloat-preload"
        self.assertEqual(fx.helper(package, "enable").returncode, 0)
        state = fx.path("/rw_data/tweaks/debloat/preload")
        meta = state / "snap" / "applauncher-wrapper.meta"
        meta.write_text(meta.read_text().replace(
            "uid=0\ngid=0", "uid=12345\ngid=12345"))
        fakebin = fx.tmp / "fakebin-chown"
        fakebin.mkdir()
        fake = fakebin / "chown"
        fake.write_text("#!/bin/sh\nexit 0\n")
        fake.chmod(0o755)
        env = fx.env()
        env["PATH"] = str(fakebin) + os.pathsep + env["PATH"]
        helper = (fx.root / "app/share/scourge/packages" / package /
                  "bin/debloat-apply.sh")
        result = subprocess.run(["sh", str(helper), "disable"], env=env,
                                text=True, capture_output=True, timeout=60)
        self.assertNotEqual(result.returncode, 0,
                            result.stdout + result.stderr)
        self.assertTrue(meta.is_file(),
                        "snapshot was cleared after failed metadata verify")

    def test_home_qml_partial_retry_repairs_marked_target(self) -> None:
        fx = self.fx
        package = "tweaks-debloat-home-qml"
        self.assertEqual(fx.helper(package, "enable").returncode, 0)
        target = fx.path("/app/share/AppHomeScreen/qml_eco3.0/HomeScreen/"
                         "QHMI_HomeScreenMain_Advanced.qml")
        self.assertIn("SCOURGE_DEBLOAT_HOME_QML_MARKER", target.read_text())
        state = fx.path("/rw_data/tweaks/debloat/home-qml")
        (state / "applied").unlink()
        (state / "payload").unlink(missing_ok=True)
        (state / "snap" / "qml-main.applied").unlink(missing_ok=True)
        target.chmod(0o600)
        os.removexattr(target, "user.debloat_test")
        result = fx.helper(package, "enable")
        self.assertEqual(result.returncode, 0,
                         f"{result.stdout} {result.stderr}")
        self.assertEqual(stat.S_IMODE(target.stat().st_mode), 0o644)
        self.assertEqual(target.stat().st_uid, 0)
        self.assertEqual(target.stat().st_gid, 0)
        self.assertEqual(os.getxattr(target, "user.debloat_test"), b"qml-label")
        self.assertIn("SCOURGE_DEBLOAT_HOME_QML_MARKER", target.read_text())
        self.assertTrue((state / "applied").is_file())
        self.assertEqual(fx.helper(package, "disable").returncode, 0)
        fx.assert_original("/app/share/AppHomeScreen/qml_eco3.0/HomeScreen/"
                           "QHMI_HomeScreenMain_Advanced.qml")

    def test_xattr_enumeration_failure_aborts_enable(self) -> None:
        fx = self.fx
        package = "tweaks-debloat-preload"
        fakebin = fx.tmp / "fakebin"
        fakebin.mkdir()
        fake = fakebin / "getfattr"
        fake.write_text("#!/bin/sh\nexit 1\n")
        fake.chmod(0o755)
        env = fx.env()
        env["PATH"] = str(fakebin) + os.pathsep + env["PATH"]
        helper = (fx.root / "app/share/scourge/packages" / package /
                  "bin/debloat-apply.sh")
        result = subprocess.run(["sh", str(helper), "enable"], env=env,
                                text=True, capture_output=True, timeout=60)
        self.assertNotEqual(result.returncode, 0,
                            result.stdout + result.stderr)
        # Nothing was certified and no target was modified.
        state = fx.path("/rw_data/tweaks/debloat/preload")
        self.assertFalse((state / "applied").exists())
        self.assertFalse((state / "payload").exists())
        fx.assert_original("/app/bin/AppLauncher.sh")
        self.assertFalse(fx.path("/rw_data/applaunch-config.json").exists())
        # A retry with working tools succeeds and certifies cleanly.
        self.assertEqual(fx.helper(package, "enable").returncode, 0)
        self.assertIn("SCOURGE_DEBLOAT_APPLAUNCHER_WRAPPER",
                      fx.path("/app/bin/AppLauncher.sh").read_text())
        self.assertEqual(fx.helper(package, "disable").returncode, 0)
        fx.assert_all_originals()

    def test_xattr_restore_failure_does_not_certify(self) -> None:
        fx = self.fx
        package = "tweaks-debloat-preload"
        fakebin = fx.tmp / "fakebin-restore"
        fakebin.mkdir()
        fake = fakebin / "setfattr"
        fake.write_text("#!/bin/sh\nexit 1\n")
        fake.chmod(0o755)
        env = fx.env()
        env["PATH"] = str(fakebin) + os.pathsep + env["PATH"]
        helper = (fx.root / "app/share/scourge/packages" / package /
                  "bin/debloat-apply.sh")
        result = subprocess.run(["sh", str(helper), "enable"], env=env,
                                text=True, capture_output=True, timeout=60)
        self.assertNotEqual(result.returncode, 0,
                            result.stdout + result.stderr)
        state = fx.path("/rw_data/tweaks/debloat/preload")
        self.assertFalse((state / "applied").exists())
        self.assertFalse((state / "payload").exists())
        self.assertFalse(fx.path("/rw_data/applaunch-config.json").exists())
        # Retry with working xattr tools repairs and certifies, then restores.
        self.assertEqual(fx.helper(package, "enable").returncode, 0)
        self.assertEqual(os.getxattr(fx.path("/app/bin/AppLauncher.sh"),
                                     b"user.debloat_test"), b"launcher-label")
        self.assertTrue((state / "applied").is_file())
        self.assertEqual(fx.helper(package, "disable").returncode, 0)
        fx.assert_all_originals()


class PreloadWrapperTests(unittest.TestCase):
    def setUp(self) -> None:
        self._tmp = tempfile.TemporaryDirectory(
            prefix="debloat-wrapper-test-", dir=TMP_ROOT)
        self.tmp = Path(self._tmp.name)
        self.root = self.tmp / "fs"
        self.root.mkdir()
        self.wrapper = (REPO / "packages/tweaks-debloat-preload/bin/"
                        "applauncher-wrapper.sh")
        self.launched = self.tmp / "launched"
        self.launcher = self.tmp / "fake-launcher"
        self.launcher.write_text(
            "#!/bin/sh\n"
            f"echo \"$@\" > {self.launched}.args\n"
            f"env > {self.launched}.env\n"
            f"echo $$ > {self.launched}.pid\n"
            "exec /bin/sleep 30\n")
        self.launcher.chmod(0o755)
        self.nice = self.tmp / "fake-nice"
        self.nice_log = self.tmp / "nice.log"
        self.nice.write_text(
            "#!/bin/sh\n"
            f"{{ printf '%s ' \"$@\"; printf '\\n'; }} >> {self.nice_log}\n"
            "shift 2\n"
            "exec \"$@\"\n")
        self.nice.chmod(0o755)
        self.pidof = self.tmp / "fake-pidof"
        self.pidof_log = self.tmp / "pidof.log"
        self.pidof_map = self.tmp / "pidof.map"
        self.pidof.write_text(
            "#!/bin/sh\n"
            f"echo \"$1\" >> {self.pidof_log}\n"
            f"awk -F= -v n=\"$1\" '$1==n {{print $2}}' {self.pidof_map}\n")
        self.pidof.chmod(0o755)
        self.config = self.tmp / "applaunch-config.json"
        self.config.write_text("{}\n")
        for pattern in ("launched.pid", "launched.args", "launched.env"):
            try:
                (self.tmp / pattern).unlink()
            except FileNotFoundError:
                pass

    def tearDown(self) -> None:
        for name in ("launcher", "early"):
            pid_file = self.tmp / name
            if pid_file.exists():
                try:
                    os.kill(int(pid_file.read_text()), 9)
                except (ProcessLookupError, ValueError):
                    pass
        self._tmp.cleanup()

    def wait_launched_pid(self, timeout: float = 3.0) -> int:
        path = self.tmp / "launched.pid"
        deadline = time.monotonic() + timeout
        while time.monotonic() < deadline:
            try:
                text = path.read_text().strip()
                if text.isdigit():
                    return int(text)
            except OSError:
                pass
            time.sleep(0.01)
        self.fail("fake launcher did not write a parseable launched.pid")

    def wait_launched_args(self, timeout: float = 3.0) -> str:
        path = self.tmp / "launched.args"
        deadline = time.monotonic() + timeout
        while time.monotonic() < deadline:
            try:
                text = path.read_text().strip()
                if text:
                    return text
            except OSError:
                pass
            time.sleep(0.01)
        self.fail("fake launcher did not write launched.args")

    def test_wrapper_jit_env_and_stock_arg(self) -> None:
        env = os.environ.copy()
        env.update({
            "SCOURGE_APPLAUNCHER_BIN": str(self.launcher),
            "SCOURGE_APPLAUNCH_CONFIG": str(self.config),
            "SCOURGE_NICE_BIN": str(self.nice),
        })
        proc = subprocess.Popen(["bash", str(self.wrapper)], env=env,
                                stdin=subprocess.DEVNULL,
                                stdout=subprocess.DEVNULL,
                                stderr=subprocess.DEVNULL)
        self.assertEqual(proc.wait(timeout=3), 0)
        self.assertEqual(self.wait_launched_args(), "3")
        pid = self.wait_launched_pid()
        (self.tmp / "launcher").write_text(str(pid))
        try:
            dumped = (self.tmp / "launched.env").read_text()
            self.assertNotIn("QV4_FORCE_INTERPRETER=", dumped)
            self.assertNotIn("QV4_NO_SSA=", dumped)
            self.assertIn("QV4_MM_MAX_CHUNK_SIZE=16384", dumped)
            self.assertIn("-n -10", self.nice_log.read_text())
        finally:
            try:
                os.kill(pid, 9)
            except ProcessLookupError:
                pass

    def test_wrapper_falls_back_to_stock_arg_without_config(self) -> None:
        self.config.unlink()
        env = os.environ.copy()
        env.update({
            "SCOURGE_APPLAUNCHER_BIN": str(self.launcher),
            "SCOURGE_APPLAUNCH_CONFIG": str(self.config),
            "SCOURGE_NICE_BIN": str(self.nice),
        })
        self.pidof_map.write_text("")
        proc = subprocess.Popen(["bash", str(self.wrapper)], env=env,
                                stdin=subprocess.DEVNULL,
                                stdout=subprocess.DEVNULL,
                                stderr=subprocess.DEVNULL)
        self.assertEqual(proc.wait(timeout=3), 0)
        self.assertEqual(self.wait_launched_args(), "3")
        pid = self.wait_launched_pid()
        try:
            os.kill(pid, 9)
        except ProcessLookupError:
            pass


class CoreToggleTests(unittest.TestCase):
    def setUp(self) -> None:
        self._tmp = tempfile.TemporaryDirectory(
            prefix="debloat-core-test-", dir=TMP_ROOT)
        self.fx = Fixture(Path(self._tmp.name))
        subprocess.run(["make", "-C", str(CORE / "src"), "tweaks_core"],
                       check=True, stdout=subprocess.DEVNULL,
                       stderr=subprocess.DEVNULL)
        self.port = 18123
        env = self.fx.env()
        env["TWEAKS_TARGET_ROOT"] = str(self.fx.root)
        self.env = env
        self.base = f"http://127.0.0.1:{self.port}"
        self.proc = None
        self.start_core()

    def start_core(self) -> None:
        self.proc = subprocess.Popen(
            [str(CORE / "src/tweaks_core"), "--rw-dir",
             str(self.fx.root / "rw_data/tweaks"), "--port", str(self.port),
             "--no-dbus"],
            env=self.env, stdout=subprocess.DEVNULL, stderr=subprocess.PIPE,
            text=True)
        deadline = time.monotonic() + 8
        while time.monotonic() < deadline:
            try:
                urllib.request.urlopen(self.base + "/status", timeout=1)
                return
            except Exception:
                time.sleep(0.05)
        self.proc.kill()
        raise AssertionError("tweaks-core did not start")

    def stop_core(self) -> None:
        if not self.proc:
            return
        self.proc.terminate()
        try:
            self.proc.wait(timeout=4)
        except subprocess.TimeoutExpired:
            self.proc.kill()
            self.proc.wait(timeout=4)
        if self.proc.stderr:
            self.proc.stderr.close()
        self.proc = None

    def tearDown(self) -> None:
        self.stop_core()
        self._tmp.cleanup()

    def get(self, path: str) -> dict:
        return json.load(urllib.request.urlopen(self.base + path, timeout=4))

    def post(self, cid: str, value: str, rev: str) -> dict:
        request = urllib.request.Request(
            f"{self.base}/control/{cid}?value={value}&state_revision={rev}",
            method="POST")
        return json.load(urllib.request.urlopen(request, timeout=8))

    def wait_default_applied(self) -> None:
        deadline = time.monotonic() + 8
        while time.monotonic() < deadline:
            try:
                if "SCOURGE_DEBLOAT_APPLAUNCHER_WRAPPER" in self.fx.path(
                        "/app/bin/AppLauncher.sh").read_text():
                    return
            except Exception:
                pass
            time.sleep(0.1)
        self.fail("default-active plugins were not applied by tweaks-core")

    def test_default_inactive_restores_partial_snapshots(self) -> None:
        fx = self.fx
        self.wait_default_applied()
        cid = "debloat.systemd-tune.enabled"
        state_dir = fx.path("/rw_data/tweaks/debloat/systemd-tune")
        state_file = state_dir / "state"
        deadline = time.monotonic() + 6
        while time.monotonic() < deadline:
            if (state_file.is_file()
                    and state_file.read_text().strip() == "off"
                    and self.get("/control/" + cid)["value"] is False):
                break
            time.sleep(0.1)
        else:
            self.fail("systemd-tune was not default-inactive off")
        self.stop_core()
        helper = fx.path("/app/share/scourge/packages/"
                         "tweaks-debloat-systemd-tune/bin/debloat-apply.sh")
        result = subprocess.run(["sh", str(helper), "enable"], env=fx.env(),
                                text=True, capture_output=True, timeout=60)
        self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
        dropin = fx.path("/etc/systemd/system/dbus.service.d/"
                         "zz-scourge-systemd-tune.conf")
        self.assertTrue(dropin.is_file())
        self.assertTrue((state_dir / "snap").is_dir())
        # Simulate an interrupted enable that never wrote applied and lost
        # its state file; default-inactive reconcile must restore snapshots.
        (state_dir / "applied").unlink()
        state_file.unlink()
        self.start_core()
        deadline = time.monotonic() + 8
        while time.monotonic() < deadline:
            if (not dropin.exists()
                    and state_file.is_file()
                    and state_file.read_text().strip() == "off"
                    and not (state_dir / "snap").exists()):
                break
            time.sleep(0.1)
        else:
            self.fail("default-inactive reconcile did not restore partial snapshots")
        self.assertIs(self.get("/control/" + cid)["value"], False)

    def test_default_active_toggle_off_on_uninstall_restore(self) -> None:
        fx = self.fx
        self.wait_default_applied()
        for short, _package, cid, _title, _order in PLUGINS:
            default_expected = short != "systemd-tune"
            doc = self.get("/control/" + cid)
            self.assertIs(doc["value"], default_expected, cid)
            rev = doc["state_revision"]
            if not default_expected:
                # Marked breaks-UI-load: fresh install starts off; explicit
                # toggle-on/off/on must still work and leave it active for
                # the later uninstall cleanup paths.
                on = self.post(cid, "true", rev)
                self.assertIs(on["value"], True, cid)
                self.assertNotEqual(on["state_revision"], rev, cid)
                doc_on = self.get("/control/" + cid)
                self.assertIs(doc_on["value"], True, cid)
                rev = doc_on["state_revision"]
            off = self.post(cid, "false", rev)
            self.assertIs(off["value"], False, cid)
            self.assertNotEqual(off["state_revision"], rev, cid)
            doc2 = self.get("/control/" + cid)
            self.assertIs(doc2["value"], False, cid)
            rev2 = doc2["state_revision"]
            on = self.post(cid, "true", rev2)
            self.assertIs(on["value"], True, cid)
            doc3 = self.get("/control/" + cid)
            self.assertIs(doc3["value"], True, cid)
        # Invalid toggle value is rejected without changing state.
        rev = self.get("/control/debloat.preload.enabled")["state_revision"]
        with self.assertRaises(urllib.error.HTTPError) as error:
            self.post("debloat.preload.enabled", "banana", rev)
        self.assertEqual(error.exception.code, 400)
        error.exception.close()
        # Simulated uninstall: remove the package tree while active; core
        # reconcile invokes the runtime restore copy and restores originals.
        package = "tweaks-debloat-home-qml"
        shutil.rmtree(fx.root / "app/share/scourge/packages" / package)
        deadline = time.monotonic() + 10
        while time.monotonic() < deadline:
            main_qml = fx.path("/app/share/AppHomeScreen/qml_eco3.0/HomeScreen/"
                               "QHMI_HomeScreenMain_Advanced.qml").read_text()
            if "SCOURGE_DEBLOAT_HOME_QML_MARKER" not in main_qml:
                break
            time.sleep(0.1)
        else:
            self.fail("core reconcile did not restore removed package")
        fx.assert_original("/app/share/AppHomeScreen/qml_eco3.0/HomeScreen/"
                           "QHMI_HomeScreenMain_Advanced.qml")
        fx.assert_original("/app/share/AppHomeScreen/qml_eco3.0/HomeScreen/"
                           "Screen_HomeScreen_Widget_Advanced.qml")
        self.assertFalse((fx.root / "rw_data/tweaks/debloat/home-qml").exists())
        # Partial/interrupted enable cleanup: snapshots must restore through
        # the runtime copy even when the applied marker was never written.
        dlt_state = fx.root / "rw_data/tweaks/debloat/dlt-throttle"
        self.assertTrue((dlt_state / "apply.sh").is_file())
        (dlt_state / "applied").unlink()
        shutil.rmtree(fx.root / "app/share/scourge/packages/"
                      "tweaks-debloat-dlt-throttle")
        deadline = time.monotonic() + 10
        while time.monotonic() < deadline:
            if not dlt_state.exists():
                break
            time.sleep(0.1)
        else:
            self.fail("core did not restore partial snapshots without applied")
        fx.assert_original("/rw_data/dlt/dlt.conf")
        self.assertFalse(dlt_state.exists())


class CoreRetryTests(unittest.TestCase):
    def setUp(self) -> None:
        self._tmp = tempfile.TemporaryDirectory(
            prefix="debloat-retry-test-", dir=TMP_ROOT)
        self.fx = Fixture(Path(self._tmp.name))
        # Simulate the manager's partial install/startup race: helper is
        # present but its assets are not installed yet.
        preload = self.fx.root / "app/share/scourge/packages/tweaks-debloat-preload"
        (preload / "config/applaunch-config.json").unlink()
        (preload / "bin/applauncher-wrapper.sh").unlink()
        subprocess.run(["make", "-C", str(CORE / "src"), "tweaks_core"],
                       check=True, stdout=subprocess.DEVNULL,
                       stderr=subprocess.DEVNULL)
        self.port = 18124
        env = self.fx.env()
        env["TWEAKS_TARGET_ROOT"] = str(self.fx.root)
        self.env = env
        self.proc = subprocess.Popen(
            [str(CORE / "src/tweaks_core"), "--rw-dir",
             str(self.fx.root / "rw_data/tweaks"), "--port", str(self.port),
             "--no-dbus"],
            env=env, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
        self.base = f"http://127.0.0.1:{self.port}"
        deadline = time.monotonic() + 8
        while time.monotonic() < deadline:
            try:
                urllib.request.urlopen(self.base + "/status", timeout=1)
                break
            except Exception:
                time.sleep(0.05)
        else:
            self.proc.kill()
            raise AssertionError("tweaks-core did not start")

    def tearDown(self) -> None:
        self.proc.terminate()
        try:
            self.proc.wait(timeout=4)
        except subprocess.TimeoutExpired:
            self.proc.kill()
            self.proc.wait(timeout=4)
        self._tmp.cleanup()

    def test_failed_default_enable_stays_active_and_retries(self) -> None:
        time.sleep(1.5)
        state_file = (self.fx.root / "rw_data/tweaks/debloat/preload/state")
        if state_file.exists():
            self.assertNotEqual(state_file.read_text().strip(), "off")
        body = json.load(urllib.request.urlopen(
            self.base + "/control/debloat.preload.enabled", timeout=4))
        self.assertIs(body["value"], True)
        # Complete the install; the pending default-active retry must apply.
        preload = self.fx.root / "app/share/scourge/packages/tweaks-debloat-preload"
        shutil.copyfile(REPO / "packages/tweaks-debloat-preload/config/"
                        "applaunch-config.json",
                        preload / "config/applaunch-config.json")
        (preload / "config/applaunch-config.json").chmod(0o644)
        shutil.copyfile(REPO / "packages/tweaks-debloat-preload/bin/"
                        "applauncher-wrapper.sh",
                        preload / "bin/applauncher-wrapper.sh")
        (preload / "bin/applauncher-wrapper.sh").chmod(0o755)
        applied_file = (self.fx.root / "rw_data/tweaks/debloat/preload/"
                        "applied")
        deadline = time.monotonic() + 7
        while time.monotonic() < deadline:
            try:
                if (
                    "SCOURGE_DEBLOAT_APPLAUNCHER_WRAPPER"
                    in self.fx.path("/app/bin/AppLauncher.sh").read_text()
                    and state_file.is_file()
                    and state_file.read_text().strip() == "on"
                    and applied_file.is_file()
                ):
                    break
            except FileNotFoundError:
                pass
            time.sleep(0.1)
        else:
            self.fail("default-active enable did not retry after install completed")
        self.assertEqual(state_file.read_text().strip(), "on")
        self.assertTrue(applied_file.is_file())


if __name__ == "__main__":
    # Ownership assertions require root semantics; re-exec in a private user
    # namespace when the developer is unprivileged so chown 0:0 is testable.
    if os.geteuid() != 0 and os.environ.get("SCOURGE_DEBLOAT_TEST_USERNS") != "1":
        if not shutil.which("unshare"):
            raise SystemExit(
                "debloat tests require root or unprivileged user namespaces "
                "(unshare -Ur) to verify ownership")
        os.environ["SCOURGE_DEBLOAT_TEST_USERNS"] = "1"
        os.execvp("unshare", ["unshare", "-Ur", sys.executable, *sys.argv])
    unittest.main(verbosity=2)
