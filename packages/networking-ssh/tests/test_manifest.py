#!/usr/bin/env python3
# SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
# SPDX-License-Identifier: AGPL-3.0-only
"""Manifest and source contract checks for the networking-ssh component."""
from __future__ import annotations

import hashlib
import json
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
REPO = ROOT.parents[1]
PAGE = REPO / "packages/scourge-ui/artifacts/qml/AppHomeScreen/qml_eco3.0/HomeScreen/scourge-packages/networking-ssh/Page.qml"


class ManifestTests(unittest.TestCase):
    def setUp(self) -> None:
        self.manifest = json.loads((ROOT / "manifest.json").read_text(encoding="utf-8"))

    def test_component_contract(self) -> None:
        self.assertEqual(self.manifest["schema"], 2)
        self.assertEqual(self.manifest["id"], "networking-ssh")
        self.assertEqual(self.manifest["lineage"], "scourge.networking-ssh")
        self.assertEqual(self.manifest["scope"], "package")
        self.assertEqual(self.manifest["services"], [])
        self.assertEqual(self.manifest["data"], [])
        self.assertEqual(self.manifest["ui"]["tiles"], [])
        self.assertEqual(self.manifest["system_changes"], [{"kind": "home-ui-refresh"}])
        requires = {(r["name"], r["version"]) for r in self.manifest["relations"]["requires"]}
        self.assertEqual(requires, {("ui.host.network", 1), ("wifi.radio", 1)})
        self.assertEqual(self.manifest["relations"]["replaces"], [])

    def test_payload_matches_artifact(self) -> None:
        wanted = hashlib.sha256(PAGE.read_bytes()).hexdigest()
        payload = {p["path"]: p for p in self.manifest["payload"]}
        self.assertEqual(payload["Page.qml"]["sha256"], wanted)
        self.assertEqual(payload["Page.qml"]["size"], len(PAGE.read_bytes()))
        page_file = next(f for f in self.manifest["files"] if f["payload"] == "Page.qml")
        self.assertEqual(page_file["prior"], {"kind": "absent"})
        self.assertTrue(page_file["destination"].endswith(
            "/HomeScreen/scourge-packages/networking-ssh/Page.qml"))

    def test_page_is_loopback_only_and_has_no_service_control(self) -> None:
        text = PAGE.read_text(encoding="utf-8")
        for needle in ("function open()", "function close()", "property bool requested: false",
                       "file:///rw_data/wifi/ports.json", "file:///rw_data/wifi/status.json",
                       "file:///etc/passwd", "function loadAccount()", "root.sshUser",
                       "/ssh/import", "/ssh?enabled=", "SPDX-License-Identifier: AGPL-3.0-only"):
            self.assertIn(needle, text)
        self.assertNotIn("ioniq", text)
        for forbidden in ("systemctl", "wifi_daemon", "/etc/systemd"):
            self.assertNotIn(forbidden, text)


if __name__ == "__main__":
    unittest.main()
