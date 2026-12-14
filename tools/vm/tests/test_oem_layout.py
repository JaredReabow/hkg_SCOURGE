#!/usr/bin/env python3
# SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
# SPDX-License-Identifier: AGPL-3.0-only
"""Host tests for packages/manager/scripts/oem_layout.py.

Hermetic: no car, no manager binary, no OEM file. The manager contract this
checks is the four-field ``OemLayout`` struct in
``packages/manager/crates/scourge-core/src/layout.rs``.
"""
from __future__ import annotations

import importlib.util
import json
import stat
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path
from unittest import mock

REPO = Path(__file__).resolve().parents[3]
SCRIPT = REPO / "packages/manager/scripts/oem_layout.py"

spec = importlib.util.spec_from_file_location("oem_layout", SCRIPT)
oem = importlib.util.module_from_spec(spec)
spec.loader.exec_module(oem)


class OemLayoutTests(unittest.TestCase):
    def setUp(self) -> None:
        self.temporary = tempfile.TemporaryDirectory(prefix="oem-layout-test-")
        self.addCleanup(self.temporary.cleanup)
        self.root = Path(self.temporary.name)

    def capture(self, **overrides) -> dict:
        value = {
            "pages": 3,
            "cells_per_page": 12,
            "occupied": [{"page": 1, "cell": 0}, {"page": 2, "cell": 11}],
            "all_apps": True,
        }
        value.update(overrides)
        return value

    def write_json(self, value: dict | str, name: str = "oem_layout.json") -> Path:
        path = self.root / name
        text = value if isinstance(value, str) else json.dumps(value, indent=2)
        path.write_text(text + ("" if text.endswith("\n") else "\n"))
        return path

    def run_cli(self, *arguments: str) -> subprocess.CompletedProcess:
        return subprocess.run(
            [sys.executable, str(SCRIPT), *arguments],
            text=True,
            capture_output=True,
        )

    # ---- schema ---------------------------------------------------------

    def test_valid_capture_is_accepted(self) -> None:
        document = self.capture()
        self.assertEqual(oem.validate_document(document), document)
        result = self.run_cli("--validate", str(self.write_json(document)))
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertIn("OK:", result.stdout)
        self.assertNotIn("WARNING", result.stderr)

    def test_duplicate_cell_is_rejected(self) -> None:
        document = self.capture(occupied=[
            {"page": 1, "cell": 0},
            {"page": 1, "cell": 0},
        ])
        with self.assertRaises(oem.LayoutError) as caught:
            oem.validate_document(document)
        self.assertIn("duplicate occupied cell", str(caught.exception))
        result = self.run_cli("--validate", str(self.write_json(document)))
        self.assertNotEqual(result.returncode, 0)
        self.assertIn("duplicate occupied cell", result.stderr)

    def test_page_out_of_range_is_rejected(self) -> None:
        for page in (0, 4):
            with self.subTest(page=page):
                document = self.capture(occupied=[{"page": page, "cell": 0}])
                with self.assertRaises(oem.LayoutError) as caught:
                    oem.validate_document(document)
                self.assertIn("page", str(caught.exception))
                result = self.run_cli(
                    "--validate", str(self.write_json(document, f"page-{page}.json")))
                self.assertNotEqual(result.returncode, 0)

    def test_cell_out_of_range_is_rejected(self) -> None:
        for cell in (-1, 12):
            with self.subTest(cell=cell):
                document = self.capture(occupied=[{"page": 1, "cell": cell}])
                with self.assertRaises(oem.LayoutError) as caught:
                    oem.validate_document(document)
                self.assertIn("cell", str(caught.exception))
                result = self.run_cli(
                    "--validate", str(self.write_json(document, f"cell-{cell}.json")))
                self.assertNotEqual(result.returncode, 0)

    def test_missing_and_extra_keys_are_rejected(self) -> None:
        missing = self.capture()
        del missing["all_apps"]
        extra = self.capture(version=1)
        cells = self.capture(occupied=[{"page": 1, "cell": 0, "width": 2}])
        short_cell = self.capture(occupied=[{"page": 1}])
        for label, document, needle in (
            ("missing top-level", missing, "missing all_apps"),
            ("extra top-level", extra, "unknown version"),
            ("extra cell", cells, "unknown width"),
            ("missing cell", short_cell, "missing cell"),
        ):
            with self.subTest(label=label):
                with self.assertRaises(oem.LayoutError) as caught:
                    oem.validate_document(document)
                self.assertIn(needle, str(caught.exception))

    def test_booleans_are_not_integers(self) -> None:
        cases = (
            ("pages", self.capture(pages=True), "boolean"),
            ("cells_per_page", self.capture(cells_per_page=True), "boolean"),
            ("cell page", self.capture(occupied=[{"page": True, "cell": 0}]),
             "boolean"),
            ("cell index", self.capture(occupied=[{"page": 1, "cell": False}]),
             "boolean"),
            ("all_apps int", self.capture(all_apps=1), "true or false"),
            ("all_apps string", self.capture(all_apps="true"), "true or false"),
        )
        for label, document, needle in cases:
            with self.subTest(label=label):
                with self.assertRaises(oem.LayoutError) as caught:
                    oem.validate_document(document)
                self.assertIn(needle, str(caught.exception))

    def test_fractional_non_finite_and_overflow_values_are_rejected(self) -> None:
        texts = {
            "fraction": '{"pages":3.0,"cells_per_page":12,'
                        '"occupied":[],"all_apps":true}',
            "nan": '{"pages":NaN,"cells_per_page":12,'
                   '"occupied":[],"all_apps":true}',
            "overflow": '{"pages":4294967296,"cells_per_page":12,'
                        '"occupied":[],"all_apps":true}',
        }
        for label, text in texts.items():
            with self.subTest(label=label):
                path = self.write_json(text, f"{label}.json")
                with self.assertRaises(oem.LayoutError):
                    oem.load_document(path)
                result = self.run_cli("--validate", str(path))
                self.assertNotEqual(result.returncode, 0)

    def test_duplicate_json_object_keys_are_rejected(self) -> None:
        documents = {
            "top-level": '{"pages":3,"cells_per_page":12,"occupied":[],'
                         '"all_apps":true,"pages":3}',
            "cell": '{"pages":3,"cells_per_page":12,'
                    '"occupied":[{"page":1,"cell":0,"cell":1}],'
                    '"all_apps":true}',
        }
        for label, text in documents.items():
            with self.subTest(label=label):
                path = self.write_json(text, f"duplicate-{label}.json")
                with self.assertRaises(oem.LayoutError) as caught:
                    oem.load_document(path)
                self.assertIn("duplicate JSON object key",
                              str(caught.exception))
                result = self.run_cli("--validate", str(path))
                self.assertNotEqual(result.returncode, 0)
                self.assertIn("duplicate JSON object key", result.stderr)

    def test_malformed_page_cell_tokens_are_rejected(self) -> None:
        target = self.root / "oem_layout.json"
        tokens = ("1", "1:", ":0", "0:0", "1:-1", "1:0:2", "a:b", "1.0:0",
                  "+1:0", "0x1:0")
        for token in tokens:
            with self.subTest(token=token):
                result = self.run_cli(
                    "--write", str(target),
                    "--pages", "3", "--cells-per-page", "12",
                    "--occupied", token, "--all-apps",
                )
                self.assertNotEqual(result.returncode, 0)
                self.assertIn("invalid PAGE:CELL token", result.stderr)
                self.assertFalse(target.exists())

        self.assertEqual(
            oem.parse_occupied(["1:0, 1:1", "2:2 2:3"]),
            [
                {"page": 1, "cell": 0},
                {"page": 1, "cell": 1},
                {"page": 2, "cell": 2},
                {"page": 2, "cell": 3},
            ])

    def test_zero_pages_or_cells_are_rejected(self) -> None:
        target = self.root / "oem_layout.json"
        cases = (
            ("pages", ["--pages", "0", "--cells-per-page", "12"]),
            ("cells", ["--pages", "3", "--cells-per-page", "0"]),
        )
        for label, options in cases:
            with self.subTest(label=label):
                result = self.run_cli(
                    "--write", str(target), *options,
                    "--occupied", "1:0", "--all-apps",
                )
                self.assertNotEqual(result.returncode, 0)
                self.assertIn("must be >= 1", result.stderr)
                self.assertFalse(target.exists())

    # ---- write ----------------------------------------------------------

    def test_write_is_atomic_and_mode_0644(self) -> None:
        target = self.root / "ui" / "oem_layout.json"
        target.parent.mkdir()
        result = self.run_cli(
            "--write", str(target),
            "--pages", "3", "--cells-per-page", "12",
            "--occupied", "1:0,1:1", "3:11",
            "--all-apps",
        )
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertEqual(stat.S_IMODE(target.stat().st_mode), 0o644)
        self.assertEqual(json.loads(target.read_text())["occupied"], [
            {"page": 1, "cell": 0},
            {"page": 1, "cell": 1},
            {"page": 3, "cell": 11},
        ])
        self.assertEqual(list(target.parent.glob(".oem_layout.json.*.tmp")), [])

        result = self.run_cli(
            "--write", str(target),
            "--pages", "3", "--cells-per-page", "12",
            "--occupied", "2:5",
            "--no-all-apps",
        )
        self.assertEqual(result.returncode, 0, result.stderr)
        replaced = json.loads(target.read_text())
        self.assertEqual(replaced["occupied"], [{"page": 2, "cell": 5}])
        self.assertFalse(replaced["all_apps"])

    def test_failed_replace_leaves_target_and_no_temp_file(self) -> None:
        target = self.root / "oem_layout.json"
        target.write_text("original\n")
        with mock.patch.object(oem.os, "replace",
                               side_effect=OSError("injected replace failure")):
            with self.assertRaises(OSError):
                oem.write_document(target, self.capture())
        self.assertEqual(target.read_text(), "original\n")
        self.assertEqual(list(self.root.glob(".oem_layout.json.*.tmp")), [])

    def test_invalid_write_is_refused_without_touching_target(self) -> None:
        target = self.root / "oem_layout.json"
        target.write_text("keep\n")
        cases = (
            ("duplicate", ["--occupied", "1:0 1:1 1:0"]),
            ("page out of range", ["--occupied", "4:0"]),
            ("cell out of range", ["--occupied", "1:12"]),
        )
        for label, extra in cases:
            with self.subTest(label=label):
                result = self.run_cli(
                    "--write", str(target),
                    "--pages", "3", "--cells-per-page", "12",
                    *extra, "--all-apps",
                )
                self.assertNotEqual(result.returncode, 0)
                self.assertEqual(target.read_text(), "keep\n")
                self.assertEqual(list(self.root.glob(".oem_layout.json.*.tmp")), [])

    def test_empty_capture_requires_synthetic_label(self) -> None:
        target = self.root / "oem_layout.json"
        result = self.run_cli(
            "--write", str(target),
            "--pages", "3", "--cells-per-page", "12",
            "--occupied", "--all-apps",
        )
        self.assertNotEqual(result.returncode, 0)
        self.assertIn("synthetic", result.stderr)
        self.assertFalse(target.exists())

        result = self.run_cli(
            "--write", str(target),
            "--pages", "3", "--cells-per-page", "12",
            "--occupied", "--synthetic", "--all-apps",
        )
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertIn("WARNING", result.stderr)
        self.assertEqual(json.loads(target.read_text())["occupied"], [])
        self.assertNotIn("synthetic", target.read_text())

    def test_validate_fails_closed_on_empty_capture(self) -> None:
        # An empty list tells the manager every OEM cell is free, so it would
        # place custom tiles over the OEM grid: refuse unless asserted.
        empty = self.write_json(self.capture(occupied=[]), "empty.json")
        result = self.run_cli("--validate", str(empty))
        self.assertNotEqual(result.returncode, 0)
        self.assertNotIn("OK:", result.stdout)
        self.assertIn("occupied is empty", result.stderr)
        self.assertIn("--synthetic", result.stderr)

        result = self.run_cli("--validate", str(empty), "--synthetic")
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertIn("OK:", result.stdout)
        self.assertIn("WARNING", result.stderr)
        self.assertIn("not stored in the document", result.stderr)

        # A capture the tool wrote earlier still needs the flag on re-read.
        written = self.root / "written-empty.json"
        result = self.run_cli(
            "--write", str(written),
            "--pages", "3", "--cells-per-page", "12",
            "--occupied", "--synthetic", "--all-apps",
        )
        self.assertEqual(result.returncode, 0, result.stderr)
        result = self.run_cli("--validate", str(written))
        self.assertNotEqual(result.returncode, 0)
        self.assertIn("occupied is empty", result.stderr)

    def test_synthetic_is_rejected_for_a_non_empty_capture(self) -> None:
        path = self.write_json(self.capture())
        result = self.run_cli("--validate", str(path), "--synthetic")
        self.assertNotEqual(result.returncode, 0)
        self.assertIn("only to an empty capture", result.stderr)

        target = self.root / "written.json"
        result = self.run_cli(
            "--write", str(target),
            "--pages", "3", "--cells-per-page", "12",
            "--occupied", "1:0", "--synthetic", "--all-apps",
        )
        self.assertNotEqual(result.returncode, 0)
        self.assertIn("only to an empty capture", result.stderr)
        self.assertFalse(target.exists())

    def test_write_refuses_missing_parent(self) -> None:
        target = self.root / "absent" / "oem_layout.json"
        result = self.run_cli(
            "--write", str(target),
            "--pages", "3", "--cells-per-page", "12",
            "--occupied", "1:0", "--all-apps",
        )
        self.assertNotEqual(result.returncode, 0)
        self.assertIn("parent directory", result.stderr)
        self.assertFalse(target.exists())

    def test_validate_missing_file_is_an_error(self) -> None:
        result = self.run_cli("--validate", str(self.root / "absent.json"))
        self.assertNotEqual(result.returncode, 0)
        self.assertIn("cannot read", result.stderr)

    # ---- manager compatibility -----------------------------------------

    def test_written_document_matches_manager_contract(self) -> None:
        target = self.root / "oem_layout.json"
        result = self.run_cli(
            "--write", str(target),
            "--pages", "3", "--cells-per-page", "12",
            "--occupied", "1:0", "2:11", "3:4",
            "--all-apps",
        )
        self.assertEqual(result.returncode, 0, result.stderr)
        document = json.loads(target.read_text())

        # OemLayout in layout.rs: pages, cells_per_page, occupied, all_apps.
        self.assertEqual(set(document),
                         {"pages", "cells_per_page", "occupied", "all_apps"})
        self.assertIs(type(document["pages"]), int)
        self.assertIs(type(document["cells_per_page"]), int)
        self.assertIs(type(document["all_apps"]), bool)
        self.assertIs(type(document["occupied"]), list)
        self.assertGreater(document["pages"], 0)
        self.assertGreater(document["cells_per_page"], 0)
        self.assertLessEqual(document["pages"], 0xFFFFFFFF)
        self.assertLessEqual(document["cells_per_page"], 0xFFFFFFFF)

        coordinates = set()
        for cell in document["occupied"]:
            self.assertEqual(set(cell), {"page", "cell"})
            self.assertIs(type(cell["page"]), int)
            self.assertIs(type(cell["cell"]), int)
            self.assertGreaterEqual(cell["page"], 1)
            self.assertLessEqual(cell["page"], document["pages"])
            self.assertGreaterEqual(cell["cell"], 0)
            self.assertLess(cell["cell"], document["cells_per_page"])
            coordinates.add((cell["page"], cell["cell"]))
        self.assertEqual(len(coordinates), len(document["occupied"]))
        self.assertTrue(target.read_text().endswith("\n"))
        json.dumps(document, allow_nan=False)


if __name__ == "__main__":
    unittest.main()
