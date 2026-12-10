#!/usr/bin/env python3
# SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
# SPDX-License-Identifier: AGPL-3.0-only
"""Historical Battery payload rebuild evidence (P2.1a).

Reconstructs the QML/unit/icon artifacts of `fec2db0` (S1) and `4ca7f8e` (S2)
from git into a disposable directory and compares sha256/size/mode against
`legacy_payload_evidence.json` and `legacy_priors.json`. It never checks out or
rewrites history, never writes into the repository, and never copies OEM bytes
into git. The released legacy daemon (b16a...) must come from the owner's local
file via BATTERY_LEGACY_DAEMON; the test proves it is not reproducible from any
tracked source.

Skips cleanly (exit 0) when the historical git objects are unavailable.
"""

from __future__ import annotations

import hashlib
import json
import os
import stat
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

TESTS = Path(__file__).resolve().parent
PACKAGE = TESTS.parent
BATTERY = PACKAGE.parent
REPO = BATTERY.parents[1]
EVIDENCE = json.loads((TESTS / "legacy_payload_evidence.json").read_text())
PRIORS = json.loads((PACKAGE / "legacy_priors.json").read_text())
INTAKE = json.loads((PACKAGE / "legacy_assets.json").read_text())
S1_COMMIT = "fec2db0fb11318a298d7ef8f8537ddca9d66cfcc"
S2_COMMIT = "4ca7f8e3459897dddb432547bababb2d36fab0ad"
DAEMON_SHA = "b16ad049cbc277d823ef9e7ae989f634b605623cba9cf824c1cda9d6c0082b0b"
DAEMON_SIZE = 1165576
BASE = Path("/tmp/opencode") if Path("/tmp/opencode").is_dir() else None

sys.path.insert(0, str(PACKAGE))
import legacy_assets  # noqa: E402  (single source for the host-path rule)


def git(*args: str, check: bool = True, binary: bool = False) -> subprocess.CompletedProcess:
    result = subprocess.run(["git", "-C", str(REPO), *args],
                            capture_output=True, text=not binary)
    if check and result.returncode != 0:
        stderr = result.stderr if isinstance(result.stderr, str) else \
            result.stderr.decode("utf-8", errors="replace")
        raise RuntimeError(f"git {' '.join(args)} failed: {stderr.strip()}")
    return result


def tree_rows(commit: str) -> dict[str, dict[str, object]]:
    """`path -> {mode, blob, size}` for one commit (sizes are numeric only)."""
    rows: dict[str, dict[str, object]] = {}
    for line in git("ls-tree", "-r", "-l", commit).stdout.splitlines():
        meta, _, path = line.partition("\t")
        parts = meta.split()
        if len(parts) != 4 or not parts[3].isdigit():
            continue
        rows[path] = {"mode": parts[0], "blob": parts[2], "size": int(parts[3])}
    return rows


def artifact(commit: str, component: str) -> dict[str, object]:
    for entry in EVIDENCE["commits"][commit]["artifacts"]:
        if entry["component"] == component:
            return entry
    raise AssertionError(f"no {component} evidence for {commit[:7]}")


class LegacyPayloadTests(unittest.TestCase):
    @classmethod
    def setUpClass(cls) -> None:
        try:
            git("rev-parse", "--is-inside-work-tree")
        except (OSError, RuntimeError) as exc:
            raise unittest.SkipTest(
                f"SKIP: git is unavailable ({exc}); P2.1a needs the repository "
                f"history") from exc
        missing = [commit for commit in EVIDENCE["commits"]
                   if git("cat-file", "-e", f"{commit}^{{commit}}",
                          check=False).returncode != 0]
        if missing:
            raise unittest.SkipTest(
                "SKIP: historical git objects are unavailable in this clone "
                f"({', '.join(commit[:7] for commit in missing)}); P2.1a needs "
                "fec2db0 and 4ca7f8e — run from a full clone")
        cls._tmp = tempfile.TemporaryDirectory(prefix="battery-legacy-payload-",
                                               dir=BASE)
        cls.root = Path(cls._tmp.name)

    @classmethod
    def tearDownClass(cls) -> None:
        cls._tmp.cleanup()

    # -- rebuild -----------------------------------------------------------
    def test_historical_artifacts_rebuild_exactly(self) -> None:
        for commit, entry in EVIDENCE["commits"].items():
            rows = tree_rows(commit)
            rebuilt = 0
            for artifact_entry in entry["artifacts"]:
                path = artifact_entry["path"]
                with self.subTest(commit=commit[:7], path=path):
                    row = rows.get(path)
                    self.assertIsNotNone(row, f"{path} is not in {commit[:7]}")
                    self.assertEqual(row["mode"], artifact_entry["mode"])
                    self.assertEqual(row["blob"], artifact_entry["blob"])
                    data = git("show", f"{commit}:{path}", binary=True).stdout
                    extracted = self.root / commit[:7] / path
                    extracted.parent.mkdir(parents=True, exist_ok=True)
                    extracted.write_bytes(data)
                    mode = int(artifact_entry["mode"][-3:], 8)
                    extracted.chmod(mode)
                    self.assertEqual(hashlib.sha256(data).hexdigest(),
                                     artifact_entry["sha256"])
                    self.assertEqual(len(data), artifact_entry["size"])
                    self.assertEqual(stat.S_IMODE(extracted.stat().st_mode), mode)
                    rebuilt += 1
            print(f"rebuilt {commit[:7]} ({entry['label']}): {rebuilt} artifacts")

    def test_priors_and_evidence_agree(self) -> None:
        for commit, entry in EVIDENCE["commits"].items():
            for artifact_entry in entry["artifacts"]:
                component = artifact_entry["component"]
                recorded = {
                    (item["sha256"], item["size"])
                    for item in PRIORS["files"].get(component) or []
                }
                pair = (artifact_entry["sha256"], artifact_entry["size"])
                if artifact_entry["in_legacy_priors"]:
                    self.assertIn(
                        pair, recorded,
                        f"{commit[:7]} {component} is missing from "
                        f"legacy_priors.json; refresh the priors")
                else:
                    self.assertNotIn(
                        pair[0], {sha for sha, _ in recorded},
                        f"{component} {artifact_entry['sha256'][:8]} is now a "
                        f"recorded prior; update tests/legacy_payload_evidence.json")
        for artifact_entry in EVIDENCE["current"]["artifacts"]:
            component = artifact_entry["component"]
            recorded = {
                (item["sha256"], item["size"])
                for item in PRIORS["files"].get(component) or []
            }
            pair = (artifact_entry["sha256"], artifact_entry["size"])
            if artifact_entry["in_legacy_priors"]:
                self.assertIn(
                    pair, recorded,
                    f"current {component} is missing from legacy_priors.json; "
                    "refresh the priors")
            else:
                self.assertNotIn(
                    pair[0], {sha for sha, _ in recorded},
                    f"current {component} is now a recorded prior; update "
                    "tests/legacy_payload_evidence.json")

    # -- the current redesign ------------------------------------------------
    def test_current_artifacts_match_the_tracked_files(self) -> None:
        for entry in EVIDENCE["current"]["artifacts"]:
            with self.subTest(component=entry["component"]):
                file = REPO / entry["path"]
                self.assertTrue(file.is_file(), f"{entry['path']} is missing")
                data = file.read_bytes()
                self.assertEqual(hashlib.sha256(data).hexdigest(),
                                 entry["sha256"])
                self.assertEqual(len(data), entry["size"])
                self.assertEqual(stat.S_IMODE(file.stat().st_mode),
                                 int(entry["mode"][-3:], 8))

    # -- the released daemon ----------------------------------------------
    def test_released_daemon_is_not_reproducible_from_source(self) -> None:
        daemon = EVIDENCE["daemon_evidence"]
        self.assertEqual(daemon["sha256"], DAEMON_SHA)
        self.assertEqual(daemon["size"], DAEMON_SIZE)
        self.assertFalse(daemon["reproducible_from_source"])
        for commit in [*EVIDENCE["commits"], "HEAD"]:
            rows = tree_rows(commit)
            same_size = sorted(path for path, row in rows.items()
                               if row["size"] == DAEMON_SIZE)
            self.assertEqual(
                same_size, [],
                f"{commit[:7]} tracks a {DAEMON_SIZE}-byte blob; the daemon "
                f"evidence must be re-checked")
            binaries = sorted(path for path in rows
                              if Path(path).name == "battery_daemon")
            self.assertEqual(
                binaries, [],
                f"{commit[:7]} tracks a battery_daemon binary; the daemon is an "
                f"owner-provided asset, never a git artifact")
        entry = next(item for item in INTAKE["assets"]
                     if item["id"] == "battery_daemon")
        self.assertEqual(entry["sha256"], DAEMON_SHA)
        self.assertEqual(entry["size"], DAEMON_SIZE)
        self.assertEqual(entry["mode"], "0755")
        self.assertEqual(entry["env"], "BATTERY_LEGACY_DAEMON")
        self.assertEqual(entry["capture_status"], "owner-provided")
        self.assertEqual(entry["set_source"], f"owner-asset:{DAEMON_SHA}")
        self.assertTrue(entry["required"])

    def test_owner_supplied_daemon_matches_the_evidence(self) -> None:
        value = os.environ.get("BATTERY_LEGACY_DAEMON")
        if not value or not Path(value).is_file():
            self.skipTest("SKIP: set BATTERY_LEGACY_DAEMON to the owner's "
                          "released legacy battery_daemon (b16a..., 1165576)"
                          " — git never carries it")
        path = Path(value)
        self.assertEqual(hashlib.sha256(path.read_bytes()).hexdigest(), DAEMON_SHA)
        self.assertEqual(path.stat().st_size, DAEMON_SIZE)
        self.assertEqual(stat.S_IMODE(path.stat().st_mode), 0o755)

    # -- lab-only priors never become production ---------------------------
    def test_lab_only_variants_are_never_production(self) -> None:
        lab = {entry.get("sha256") or entry.get("sha256_prefix"): entry
               for entry in INTAKE["lab_only"]}
        self.assertIn("f1698951", lab)
        self.assertEqual(lab["f1698951"]["size"], 1166104)
        self.assertFalse(lab["f1698951"]["production"])
        provisional = ("d8aeac69860dcdccc2c70879ad0b050bb4a59227428d79b45929652e25f561af")
        self.assertIn(provisional, lab)
        self.assertEqual(lab[provisional]["size"], 1199192)
        self.assertFalse(lab[provisional]["production"])
        for entry in INTAKE["sets"]:
            self.assertNotIn(provisional, str(entry["set_source"]))
            for member in (entry.get("members") or {}).values():
                self.assertNotEqual(member.get("sha256"), provisional)
        evidence_lab = {item.get("sha256") or item.get("sha256_prefix"): item["size"]
                        for item in EVIDENCE["daemon_evidence"]["lab_only"]}
        self.assertEqual(evidence_lab,
                         {key: entry["size"] for key, entry in lab.items()})

    # -- intake sets stay capture-pending ----------------------------------
    def test_intake_sets_match_the_rebuilt_pages(self) -> None:
        sets = {entry["set_id"]: entry for entry in INTAKE["sets"]}
        self.assertEqual(sorted(sets), ["S1", "S2"])
        for set_id, commit in (("S1", S1_COMMIT), ("S2", S2_COMMIT)):
            entry = sets[set_id]
            expected = artifact(commit, "BatteryPage.qml")
            self.assertEqual(entry["capture_status"], "capture-pending")
            self.assertEqual(entry["set_source"], "capture-pending")
            self.assertFalse(entry["production"])
            self.assertTrue(entry["blocked_by"])
            self.assertEqual(entry["members"]["BatteryPage.qml"],
                             {"sha256": expected["sha256"],
                              "size": expected["size"]})
        s1_page = artifact(S1_COMMIT, "BatteryPage.qml")
        self.assertEqual(s1_page["sha256"],
                         "17fc8bf24569a0bc0a5b6fd1c8adaf46ef72f0563c921b063d9b443486c5fb86")
        self.assertEqual(s1_page["size"], 44523)

    # -- evidence hygiene --------------------------------------------------
    def test_evidence_carries_metadata_only(self) -> None:
        text = (TESTS / "legacy_payload_evidence.json").read_text()
        self.assertEqual(legacy_assets.host_path_lines(text), [])
        self.assertNotIn("://", text)
        self.assertLess(len(text), 64 * 1024)
        for commit, entry in EVIDENCE["commits"].items():
            for artifact_entry in entry["artifacts"]:
                self.assertFalse(artifact_entry["path"].startswith("/"))
                self.assertNotIn(": ", artifact_entry["path"])
        self.assertEqual({entry["mode"] for entry in
                          EVIDENCE["commits"][S1_COMMIT]["artifacts"]}, {"100644"})

    def test_rebuilds_stay_outside_the_repository(self) -> None:
        root = self.root.resolve()
        repo = REPO.resolve()
        self.assertNotEqual(root, repo)
        self.assertNotIn(repo, root.parents,
                         "the rebuild must never run inside the repository")
        # setUpClass prefers /tmp/opencode when it exists and otherwise uses
        # tempfile's default, so the containment check must follow that choice
        # instead of assuming TMPDIR.
        expected = BASE.resolve() if BASE is not None \
            else Path(tempfile.gettempdir()).resolve()
        self.assertIn(expected, root.parents,
                      f"the rebuild root must live under {expected}")
        allowed = {S1_COMMIT[:7], S2_COMMIT[:7]}
        self.assertLessEqual({path.name for path in root.iterdir()}, allowed,
                             "only the disposable rebuild directories may exist")


if __name__ == "__main__":
    unittest.main()
