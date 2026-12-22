#!/usr/bin/env python3
# SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
# SPDX-License-Identifier: AGPL-3.0-only
"""Host contract tests for the draft Weather schema-2 source bundle."""

from __future__ import annotations

import hashlib
from pathlib import Path
import sys
import tempfile
import unittest
from unittest import mock

WEATHER = Path(__file__).resolve().parents[2]
sys.path.insert(0, str(WEATHER))
import build_bundle  # noqa: E402


class BundleTests(unittest.TestCase):
    def setUp(self) -> None:
        self.tmp = tempfile.TemporaryDirectory(prefix="weather-bundle-", dir="/tmp/opencode")
        self.root = Path(self.tmp.name)
        self.commands = []

    def tearDown(self) -> None:
        self.tmp.cleanup()

    def fake_run(self, command, **kwargs):
        self.commands.append(command)
        out = Path(command[command.index("-o") + 1])
        out.write_bytes(b"weather-test-binary\n")

    def build(self, name: str = "bundle"):
        out = self.root / name
        with mock.patch.object(build_bundle.subprocess, "run", side_effect=self.fake_run):
            manifest = build_bundle.build(out, "go")
        return out, manifest

    def test_manifest_hashes_generation_and_source_contract(self) -> None:
        out, manifest = self.build()
        self.assertEqual(manifest["version"], "0.2.3")
        self.assertEqual(manifest["relations"]["requires"], [{"name": "scourge.proxy", "version": 1}])
        self.assertEqual(manifest["validation"]["level"], "offline-only")
        self.assertIn("manager plan", manifest["validation"]["facets"])
        self.assertIn("vendor Qt 5.4 VM smoke", manifest["validation"]["facets"])
        tile = manifest["ui"]["tiles"][0]
        generation = tile.get("qml_generation", 1)
        self.assertEqual(generation, 1)
        self.assertFalse(tile["allow_driving"])
        self.assertEqual(manifest["services"][0]["listen"], [{
            "protocol": "tcp", "address": "127.0.0.1", "port": 48768, "scope": "loopback"
        }])

        for entry in manifest["payload"]:
            payload = out / "payload" / entry["path"]
            data = payload.read_bytes()
            self.assertEqual(hashlib.sha256(data).hexdigest(), entry["sha256"])
            self.assertEqual(len(data), entry["size"])
        self.assertEqual(len(manifest["files"]), len(manifest["payload"]))

        tile_path = out / "payload/qml/AppHomeScreen/qml_eco3.0/component/scourge-packages/weather/Tile.qml"
        page_path = out / "payload/qml/AppHomeScreen/qml_eco3.0/HomeScreen/scourge-packages/weather/Page.qml"
        tile_text = tile_path.read_text()
        page_text = page_path.read_text()
        self.assertIn('import "../../common"', tile_text)
        self.assertNotIn('import "../../../../common"', tile_text)
        self.assertIn(f"property int qmlGeneration: {generation}", tile_text)
        self.assertIn(f"property int qmlGeneration: {generation}", page_text)
        self.assertIn("item.closed.connect(root.requestClose)", page_text)
        layout = (WEATHER.parent.parent / "packages/manager/crates/scourge-core/src/layout.rs").read_text()
        # The branch base publishes a constant 1; current main publishes the
        # manifest-owned per-tile generation. Both must stay compatible with
        # this bundle's default generation and QML markers.
        self.assertRegex(layout, r'"qml_generation"\s*:\s*(?:1|tile\.qml_generation)')
        expected_common = out / "payload/qml/AppHomeScreen/qml_eco3.0/component/common"
        self.assertEqual((tile_path.parent / "../../common").resolve(), expected_common.resolve())

        service = (out / "payload/systemd/weather.service").read_text()
        self.assertNotIn("WEATHER_LISTEN", service)
        self.assertNotIn("WEATHER_EGRESS_INTERFACES", service)
        self.assertIn("Wants=scourge-proxy.service", service)
        self.assertIn("After=network.target scourge-proxy.service", service)
        self.assertIn("-buildvcs=false", self.commands[0])
        self.assertIn("-trimpath", self.commands[0])
        self.assertIn('version         = "0.2.3"', (WEATHER / "backend/weather.go").read_text())
        self.assertIn('uiVersion: "0.2.3"', (WEATHER / "ui/WeatherPage.qml").read_text())
        self.assertIn("SPDX-License-Identifier: AGPL-3.0-only", (WEATHER / "backend/go.mod").read_text())
        self.assertIn("SPDX-License-Identifier: AGPL-3.0-only", (WEATHER / "package/.gitignore").read_text())
        self.assertFalse((WEATHER / "backend/egress.go").exists())

    def test_repeated_build_is_identical(self) -> None:
        first_out, first = self.build("first")
        second_out, second = self.build("second")
        self.assertEqual(first, second)
        for entry in first["payload"]:
            self.assertEqual(
                (first_out / "payload" / entry["path"]).read_bytes(),
                (second_out / "payload" / entry["path"]).read_bytes(),
            )

    def test_existing_output_is_refused(self) -> None:
        out, _ = self.build()
        with self.assertRaises(FileExistsError):
            build_bundle.build(out, "go")


if __name__ == "__main__":
    unittest.main()
