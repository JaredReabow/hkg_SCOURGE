#!/usr/bin/env python3
# SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
# SPDX-License-Identifier: AGPL-3.0-only
"""Host tests for tweaks-debloat-systemd-tune drop-ins, helper and manifest."""
from __future__ import annotations

import hashlib
import json
import subprocess
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
MANIFEST = ROOT / "manifest.json"
BUILD_MANIFEST = ROOT / "scripts/build_manifest.py"
DROPIN_DIR = ROOT / "systemd" / "dropins"
HELPER = ROOT / "bin" / "debloat-apply.sh"
NOOP = ROOT / "config" / "system-generators-noop.sh"

TUNED_UNITS = {
    "dbus.service", "pas-daemon.service",
    "dbus-com.lge.car.micom.service", "Dbuslaunch.service",
    "ApplicationLauncher.service",
}
LOW_PRIORITY_UNITS = {"dlt.service", "dlt-system.service"}
EXPECTED_UNITS = TUNED_UNITS | LOW_PRIORITY_UNITS
FORBIDDEN_UNITS = {
    "watchdogd.service", "sinon.service", "carplay_iAP2.service",
    "carplay_mdnsd.service", "connman.service", "usb-automount.service",
    "AudioManager.service", "smack.mount", "smack.service",
    "smack-setup.service", "dbus.socket",
}
GENERATORS = {
    "systemd-dbus1-generator": "94d83209ea641bde47173d86912c9f8b2655b9c4c8bac76ce8f1d6830940369f",
    "systemd-debug-generator": "16eeba98041ca7a03beec3b8bd4abb27ea6d93a90c171e8bdcee963060514e59",
    "systemd-gpt-auto-generator": "2fbbba461b8c33df23a1c6ad378a02487a5dc689ca51229378de47e2260204bb",
    "systemd-hibernate-resume-generator": "1aa3edcd01881c162903644121aefd6a4c2709260223698e7ce52cef6daf3b68",
    "systemd-rc-local-generator": "282fc91320aec87b86e2ff7b392b7739dffb1a4f69eb9a5f96e53cb7531ab297",
    "systemd-system-update-generator": "d464f3e39d9bedf952bb68e0c3ae7be6bfd8c26a5a5a52cbbc00371f06e8b3e3",
}


def sha256(data: bytes) -> str:
    return hashlib.sha256(data).hexdigest()


def parse_dropin(path: Path) -> dict[str, list[tuple[str, str]]]:
    sections: dict[str, list[tuple[str, str]]] = {}
    current = None
    for raw in path.read_text().splitlines():
        line = raw.strip()
        if not line or line.startswith(("#", ";")):
            continue
        if line.startswith("[") and line.endswith("]"):
            current = line[1:-1]
            sections.setdefault(current, [])
            continue
        if current is None or "=" not in line:
            raise AssertionError(f"bad drop-in line in {path}: {raw!r}")
        key, value = line.split("=", 1)
        sections[current].append((key.strip(), value.strip()))
    return sections


class SystemdTuneTests(unittest.TestCase):
    def test_manifest_contract(self) -> None:
        manifest = json.loads(MANIFEST.read_text())
        self.assertEqual(manifest["schema"], 2)
        self.assertEqual(manifest["id"], "tweaks-debloat-systemd-tune")
        self.assertEqual(manifest["class"], "mod")
        self.assertEqual(manifest["scope"], "system")
        self.assertEqual(manifest["lineage"],
                         "scourge.tweaks-debloat-systemd-tune")
        self.assertTrue(manifest["removable"])
        self.assertTrue(manifest["requires_reboot"])
        self.assertEqual(manifest["services"], [])
        self.assertEqual(manifest["system_changes"], [])
        self.assertEqual(manifest["operations"], [])
        self.assertEqual(manifest["validation"]["level"], "wip")
        controls = manifest["ui"]["contributions"][0]["controls"]
        self.assertEqual(len(controls), 1)
        self.assertEqual(controls[0]["id"],
                         "debloat.systemd-tune.enabled")
        self.assertEqual(controls[0]["title"],
                         "Tweak: Debloat - systemd-tune")
        self.assertEqual(controls[0]["group"], "Debloat")
        self.assertIs(controls[0]["default"], False)
        self.assertIs(controls[0]["allow_driving"], True)
        files = {f["payload"]: f for f in manifest["files"]}
        self.assertEqual(len(files), 1 + 1 + len(EXPECTED_UNITS) + 1)
        helper_entry = files["bin/debloat-apply.sh"]
        self.assertEqual(helper_entry["mode"], 0o755)
        self.assertEqual(helper_entry["sha256"], sha256(HELPER.read_bytes()))
        noop_entry = files["config/system-generators-noop.sh"]
        self.assertEqual(noop_entry["destination"],
                         "/app/share/scourge/packages/tweaks-debloat-systemd-tune/config/system-generators-noop.sh")
        self.assertEqual(noop_entry["mode"], 0o755)
        self.assertEqual(noop_entry["sha256"], sha256(NOOP.read_bytes()))
        for unit in EXPECTED_UNITS:
            entry = files[f"systemd/dropins/{unit}.conf"]
            self.assertEqual(entry["destination"],
                             f"/app/share/scourge/packages/tweaks-debloat-systemd-tune/systemd/dropins/{unit}.conf")
            self.assertEqual(entry["mode"], 0o644)
            self.assertEqual(entry["sha256"],
                             sha256((DROPIN_DIR / f"{unit}.conf").read_bytes()))
        serialized = json.dumps(manifest)
        for forbidden in FORBIDDEN_UNITS:
            self.assertNotIn(forbidden, serialized)
        self.assertNotIn("/lib/", serialized)

    def test_dropin_inventory_and_directives(self) -> None:
        actual = {p.stem for p in DROPIN_DIR.glob("*.conf")}
        self.assertEqual(actual, EXPECTED_UNITS)
        helper = HELPER.read_text()
        for gen, sha in GENERATORS.items():
            self.assertIn(gen, helper)
            self.assertIn(sha, helper)
        self.assertIn("exit 0", NOOP.read_text())
        for path in sorted(DROPIN_DIR.glob("*.conf")):
            text = path.read_text()
            self.assertIn("SPDX-FileCopyrightText: 2026 The SCOURGE Project",
                          text)
            self.assertIn("SPDX-License-Identifier: AGPL-3.0-only", text)
            # Never change boot ordering/default dependencies again.
            self.assertNotIn("DefaultDependencies", text, path)
            self.assertNotIn("Before", text, path)
            self.assertNotIn("Wants", text, path)
            sections = parse_dropin(path)
            if path.stem in LOW_PRIORITY_UNITS:
                self.assertEqual(set(sections), {"Service"}, path)
                self.assertEqual(sections["Service"], [("Nice", "15")], path)
                self.assertNotIn("After", text)
            else:
                self.assertEqual(set(sections), {"Service"})
                self.assertNotIn("After", text)
                self.assertEqual(dict(sections.get("Service", [])),
                                 {"Nice": "-10"})

    def test_expected_effects(self) -> None:
        def directives(unit: str) -> dict[str, str]:
            parsed = parse_dropin(DROPIN_DIR / f"{unit}.conf")
            return {f"{sec}.{key}": value
                    for sec, entries in parsed.items()
                    for key, value in entries}

        for unit in TUNED_UNITS:
            self.assertEqual(directives(unit).get("Service.Nice"), "-10", unit)
        for unit in LOW_PRIORITY_UNITS:
            self.assertEqual(directives(unit).get("Service.Nice"), "15", unit)
        for unit in EXPECTED_UNITS:
            self.assertNotIn("Unit.DefaultDependencies", directives(unit), unit)

    def test_build_manifest_is_reproducible(self) -> None:
        result = subprocess.run(
            ["python3", str(BUILD_MANIFEST)], cwd=ROOT,
            text=True, capture_output=True, timeout=60)
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertIn("reproducible", result.stdout)


if __name__ == "__main__":
    unittest.main(verbosity=2)
