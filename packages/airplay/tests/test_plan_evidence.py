#!/usr/bin/env python3
# SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
# SPDX-License-Identifier: AGPL-3.0-only
"""Drift check between the documented AirPlay plan evidence and a fresh plan.

Opt-in: it is not part of `test_scpkg.py` and not wired into `make test`. It
builds both bundles from fixed fixture binaries, plans them through the
current manager with a throwaway state root, and fails when
`docs/plan-evidence.json`, the values quoted in `docs/PACKAGE.md`, or the
file counts in `docs/STATUS.md` disagree with that plan.

    python3 packages/airplay/tests/test_plan_evidence.py --build-manager
"""
from __future__ import annotations

import argparse
import json
import os
import re
import subprocess
import sys
import tarfile
import tempfile
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]     # packages/airplay
REPO = ROOT.parents[1]
BUILD_SCRIPT = ROOT / "scripts/build_scpkg.py"
EVIDENCE = ROOT / "docs/plan-evidence.json"
DOCS = {
    "package": ROOT / "docs/PACKAGE.md",
    "status": ROOT / "docs/STATUS.md",
    "guide": REPO / "docs/27-airplay.md",
    "package_readme": ROOT / "package/README.md",
}
FIXTURES = ("airplay-receiver", "airplay-supervisor", "airplay-helper",
            "airplay-audio")
# The evidence covers exactly these two bundles; a third key would be
# unchecked coverage and a missing key would silently shrink the gate.
BUNDLES = ("airplay", "airplay-owner-override")
BUNDLE_KEYS = {"version", "files", "plan_id", "plan_sha256", "warnings"}
WARNING_KEYS = {"id", "family", "severity", "h1"}
EVIDENCE_KEYS = {"format", "recorded", "manager_version", "firmware",
                 "payload", "trust", "bundles"}
HEX64 = re.compile(r"(?<![0-9a-f])[0-9a-f]{64}(?![0-9a-f])", re.IGNORECASE)
PLAN16 = re.compile(r"\bplan-[0-9a-f]{16}\b", re.IGNORECASE)
COUNT_ROW = re.compile(r"(\d+) files normal / (\d+) owner")
NORMAL_LABEL = re.compile(r"\bnormal\s+plan_id\b")
OWNER_LABEL = re.compile(r"\bowner\s+plan_id\b")
EVIDENCE_FORMAT = "scourge-airplay-plan-evidence-v1"
# Wording that must be gone everywhere: the stale "the platform still owes
# this package a security-reduction H1" claim, in any line wrapping or
# markdown emphasis. See docs/PACKAGE.md (Blockers) and package/README.md.
STALE_H1 = re.compile(r"no\s+security-reduction\s+h1")
STALE_CLASS = re.compile(
    r"must (?:also )?classify|must be classified|"
    r"needs? explicit platform (?:high-severity )?classification|"
    r"until the platform (?:supplies|classifies)")
# The commit this phase started from; its docs contain the stale claim the
# detector must reject. Only used for the historical regression test.
STALE_BASELINE = "ee7ca33"
# Verbatim ee7ca33 fragments (line wrapping included) the detector must flag.
STALE_FORMS = {
    "PACKAGE.md no-H1 bullet (wrapped)":
        "  `validation-not-car` soft warnings. The owner plan has no\n"
        "  security-reduction H1. This is plan evidence only;",
    "PACKAGE.md blocker (wrapped)":
        "- Owner-override safety classification: the Phase 1B planner emits no\n"
        "  security-reduction H1 for this package;",
    "PACKAGE.md must-be-classified":
        "`airplay-owner-override` package is a security reduction and must be "
        "classified\nby the platform as a hard/H1 warning",
    "package/README.md must-also-classify":
        "the platform must also classify\nthe owner override as a "
        "security-reduction H1 warning",
    "package/README.md needs-classification":
        "- The owner override needs explicit platform high-severity "
        "classification;",
}
# Post-P1 phrasing that must stay clean (the wording §4 proposes).
FIXED_FORMS = {
    "PACKAGE.md owner paragraph":
        "it declares `provides: airplay.owner-override@1` and a hard conflict "
        "with `airplay.park-only@1`, and the platform maps that capability to "
        "the `airplay-owner-override` hard/H1 warning with explicit owner "
        "consent.",
    "PACKAGE.md blocker":
        "the platform emits the `airplay-owner-override` hard/H1 warning for "
        "this capability, so apply needs every hard-warning ID plus "
        "`--confirm-h1`. The classification gap is closed.",
}

OPTIONS = argparse.Namespace(build_manager=False, pkg_bin=None)


def fixture_bytes(name: str) -> bytes:
    return f"#!/bin/sh\n# fake {name}\nexit 0\n".encode()


def squash(text: str) -> str:
    """Collapse wrapping and emphasis so prose checks see one flat line."""
    text = text.replace("**", "").replace("*", "").replace("`", "")
    return re.sub(r"\s+", " ", text).strip().lower()


def stale_wording(text: str) -> list[str]:
    """Return one description per stale claim found in `text`."""
    flat = squash(text)
    findings = []
    for label, pattern in (("no-H1 claim", STALE_H1),
                           ("classification claim", STALE_CLASS)):
        for match in pattern.finditer(flat):
            lo = max(0, match.start() - 40)
            hi = min(len(flat), match.end() + 40)
            findings.append(f"{label}: …{flat[lo:hi]}…")
    return findings


def evidence_bullet(text: str) -> str:
    """The squashed `- Phase 1B planner …` bullet of PACKAGE.md."""
    lines = text.splitlines()
    starts = [i for i, line in enumerate(lines)
              if line.startswith("- Phase 1B planner")]
    if len(starts) != 1:
        raise AssertionError(
            "PACKAGE.md must have exactly one '- Phase 1B planner' bullet, "
            f"found {len(starts)}")
    start = starts[0]
    end = len(lines)
    for i in range(start + 1, len(lines)):
        if lines[i].startswith("- ") or lines[i].startswith("#"):
            end = i
            break
    return squash("\n".join(lines[start:end]))


def extract_bundle(archive: Path, dest: Path) -> None:
    dest.mkdir(parents=True)
    with tarfile.open(archive, "r:gz") as tar:
        for member in tar.getmembers():
            if member.name.startswith("/") or ".." in Path(member.name).parts:
                raise AssertionError(f"unsafe archive member: {member.name}")
            target = dest / member.name
            if member.isdir():
                target.mkdir(parents=True, exist_ok=True)
                continue
            if not member.isfile():
                raise AssertionError(f"non-file archive member: {member.name}")
            target.parent.mkdir(parents=True, exist_ok=True)
            handle = tar.extractfile(member)
            assert handle is not None
            target.write_bytes(handle.read())
            target.chmod(member.mode & 0o777)


def plan_env(root: Path, fs_root: Path) -> dict:
    env = os.environ.copy()
    for key in ("SCOURGE_ROOT", "SCOURGE_FS_ROOT", "SCOURGE_GATES",
                "SCOURGE_SIGNING_KEY"):
        env.pop(key, None)
    env["SCOURGE_ROOT"] = str(root)
    env["SCOURGE_FS_ROOT"] = str(fs_root)
    return env


def manager_binary(work: Path) -> Path:
    if OPTIONS.build_manager and OPTIONS.pkg_bin:
        raise SystemExit("--build-manager and --pkg-bin are mutually exclusive")
    if OPTIONS.build_manager:
        out = work / "manager-out"
        result = subprocess.run(
            ["sh", str(REPO / "packages/manager/scripts/build.sh"), str(out)],
            cwd=REPO, capture_output=True, text=True,
        )
        if result.returncode != 0:
            raise SystemExit("manager build failed:\n" + result.stderr[-4000:])
        return out / "bin/scourge-pkg"
    if OPTIONS.pkg_bin:
        path = Path(OPTIONS.pkg_bin).expanduser().resolve()
        if not path.is_file() or not os.access(path, os.X_OK):
            raise SystemExit(f"no executable scourge-pkg at {path}")
        return path
    raise SystemExit(
        "no manager binary: pass --build-manager (builds from source) or "
        "--pkg-bin PATH / SCOURGE_PKG_BIN"
    )


class PlanEvidenceTest(unittest.TestCase):
    @classmethod
    def setUpClass(cls) -> None:
        cls.tmp = tempfile.TemporaryDirectory(prefix="airplay-plan-evidence.")
        cls.work = Path(cls.tmp.name)
        cls.evidence = json.loads(EVIDENCE.read_text(encoding="utf-8"))
        missing = [b for b in BUNDLES
                   if b not in cls.evidence.get("bundles", {})]
        if missing:
            raise AssertionError(
                f"plan-evidence.json is missing bundle(s) {missing}; the "
                f"evidence must cover exactly {list(BUNDLES)}")
        cls._preflight()

        fixtures = cls.work / "fixtures"
        fixtures.mkdir()
        for name in FIXTURES:
            path = fixtures / name
            path.write_bytes(fixture_bytes(name))
            path.chmod(0o755)

        build_env = os.environ.copy()
        build_env.pop("SCOURGE_SIGNING_KEY", None)
        for name, key in zip(FIXTURES, (
                "AIRPLAY_RECEIVER_BIN", "AIRPLAY_SUPERVISOR_BIN",
                "AIRPLAY_HELPER_BIN", "AIRPLAY_AUDIO_BIN")):
            build_env[key] = str(fixtures / name)
        build_env["AIRPLAY_OWNER_RECEIVER_BIN"] = str(
            fixtures / "airplay-receiver")
        cls.out = cls.work / "out"
        result = subprocess.run(
            [sys.executable, str(BUILD_SCRIPT), "--allow-unsigned",
             "--no-build", "--out", str(cls.out)],
            cwd=ROOT, env=build_env, capture_output=True, text=True,
        )
        if result.returncode != 0:
            raise SystemExit("bundle build failed:\n" + result.stderr[-4000:])

        cls.pkg_bin = manager_binary(cls.work)
        cls.fs_root = cls.work / "fs"
        cls.fs_root.mkdir()
        cls.env = plan_env(cls.work / "state", cls.fs_root)
        cls.plans: dict[str, dict] = {}
        cls.bundles: dict[str, Path] = {}
        for bundle_id in BUNDLES:
            spec = cls.evidence["bundles"][bundle_id]
            cls.bundles[bundle_id] = cls._extract(bundle_id, spec["version"])
            cls.plans[bundle_id] = cls._plan(cls.bundles[bundle_id])

    @classmethod
    def tearDownClass(cls) -> None:
        cls.tmp.cleanup()

    @classmethod
    def _preflight(cls) -> None:
        # Without the fetched rust-airplay LICENSE the bundle loses one file and
        # every recorded plan hash moves; say so instead of failing obscurely.
        required = {
            REPO / "third_party/rust/vendor/airplay/rust-airplay/LICENSE":
                "run scripts/00_fetch_third_party.sh",
            ROOT / "docs/THIRD_PARTY_NOTICES.md": "tracked file is missing",
            REPO / "config/update_gates.json":
                "gitignored, generated: python3 tools/gen_update_gates.py",
        }
        missing = [f"{path}: {why}" for path, why in required.items()
                   if not path.is_file()]
        if missing:
            raise SystemExit("missing bundle inputs:\n  " + "\n  ".join(missing))

    @classmethod
    def _extract(cls, bundle_id: str, version: str) -> Path:
        archive = cls.out / f"{bundle_id}-{version}.scpkg"
        dest = cls.work / "bundles" / bundle_id
        extract_bundle(archive, dest)
        return dest

    @classmethod
    def _plan(cls, bundle: Path) -> dict:
        result = subprocess.run(
            [str(cls.pkg_bin), "plan", str(bundle), "--json", "--allow-unsigned"],
            env=cls.env, capture_output=True, text=True,
        )
        if result.returncode != 0:
            raise AssertionError(f"plan failed for {bundle}:\n{result.stderr}")
        return json.loads(result.stdout)

    def test_evidence_format_and_manager_version(self) -> None:
        self.assertEqual(set(self.evidence), EVIDENCE_KEYS,
                         "plan-evidence.json carries an unexpected key; "
                         "artifact IDs are not committed")
        self.assertEqual(self.evidence["format"], EVIDENCE_FORMAT)
        self.assertIn("fixture", self.evidence["payload"].lower())
        self.assertIn("not the built receiver", self.evidence["payload"])
        text = (REPO / "packages/manager/Cargo.toml").read_text(encoding="utf-8")
        match = re.search(r'^version\s*=\s*"([^"]+)"', text, re.MULTILINE)
        self.assertIsNotNone(match, "no version in packages/manager/Cargo.toml")
        self.assertEqual(self.evidence["manager_version"], match.group(1))

    def test_evidence_bundle_set_is_fixed(self) -> None:
        self.assertEqual(set(self.evidence["bundles"]), set(BUNDLES),
                         "the evidence must cover exactly the documented pair")
        for bundle_id, spec in self.evidence["bundles"].items():
            self.assertEqual(set(spec), BUNDLE_KEYS, bundle_id)
            for warning in spec["warnings"]:
                self.assertEqual(set(warning), WARNING_KEYS,
                                 f"{bundle_id}: {warning.get('id')}")

    def test_plan_identity_matches_evidence(self) -> None:
        for bundle_id, spec in self.evidence["bundles"].items():
            plan = self.plans[bundle_id]
            self.assertEqual(plan["id"], bundle_id)
            self.assertEqual(plan["version"], spec["version"])
            self.assertEqual(plan["trust"], self.evidence["trust"])
            self.assertEqual(plan["plan_sha256"], spec["plan_sha256"])
            self.assertEqual(plan["plan_id"], spec["plan_id"])
            self.assertEqual(plan["plan_id"],
                             "plan-" + spec["plan_sha256"][:16])

    def test_file_counts_match_evidence(self) -> None:
        for bundle_id, spec in self.evidence["bundles"].items():
            self.assertEqual(len(self.plans[bundle_id]["files"]), spec["files"],
                             bundle_id)

    def test_warnings_match_evidence(self) -> None:
        for bundle_id, spec in self.evidence["bundles"].items():
            got = [(w["id"], w["family"], w["severity"], w["h1"])
                   for w in self.plans[bundle_id]["warnings"]]
            want = [(w["id"], w["family"], w["severity"], w["h1"])
                    for w in spec["warnings"]]
            self.assertEqual(got, want, bundle_id)

    def test_owner_override_is_hard_h1_and_normal_is_not(self) -> None:
        owner = [w for w in self.plans["airplay-owner-override"]["warnings"]
                 if w["family"] == "airplay-owner-override"]
        self.assertEqual(len(owner), 1)
        self.assertEqual(owner[0]["severity"], "hard")
        self.assertTrue(owner[0]["h1"])
        self.assertFalse(
            [w for w in self.plans["airplay"]["warnings"]
             if w["family"] == "airplay-owner-override"])

    def test_firmware_matches_gates_and_evidence(self) -> None:
        gates = json.loads(
            (REPO / "config/update_gates.json").read_text(encoding="utf-8"))
        self.assertEqual(self.evidence["firmware"], gates["firmware"])
        for bundle_id, plan in self.plans.items():
            self.assertEqual(plan["firmware"], gates["firmware"], bundle_id)

    def test_plan_is_deterministic(self) -> None:
        for bundle_id in BUNDLES:
            again = self._plan(self.bundles[bundle_id])
            self.assertEqual(again["plan_sha256"],
                             self.plans[bundle_id]["plan_sha256"], bundle_id)
            self.assertEqual(again["consent_fp"],
                             self.plans[bundle_id]["consent_fp"], bundle_id)

    def test_docs_quote_pinned_evidence(self) -> None:
        text = DOCS["package"].read_text(encoding="utf-8")
        bullet = evidence_bullet(text)
        normal = self.evidence["bundles"]["airplay"]
        owner = self.evidence["bundles"]["airplay-owner-override"]
        problems = []

        # Each bundle's values must sit in the clause that names that bundle;
        # the clauses are split on the `owner plan_id` label, so swapping the
        # two sets of values (labels untouched) fails.
        normal_labels = list(NORMAL_LABEL.finditer(bullet))
        owner_labels = list(OWNER_LABEL.finditer(bullet))
        clauses = {}
        if len(normal_labels) != 1 or len(owner_labels) != 1:
            problems.append(
                "PACKAGE.md evidence bullet must name each bundle once via "
                "'normal `plan_id`' and 'owner `plan_id`'; found "
                f"{len(normal_labels)} normal / {len(owner_labels)} owner")
        elif normal_labels[0].start() >= owner_labels[0].start():
            problems.append("PACKAGE.md evidence bullet lists owner before "
                            "normal")
        else:
            clauses = {
                "normal": (bullet[normal_labels[0].start():
                                  owner_labels[0].start()],
                           normal, "owner", owner),
                "owner": (bullet[owner_labels[0].start():], owner, "normal",
                          normal),
            }
        for clause_name, (clause, spec, other_name, other) in clauses.items():
            if spec["plan_id"] not in clause:
                problems.append(f"PACKAGE.md {clause_name} clause does not "
                                f"quote plan_id {spec['plan_id']}")
            if spec["plan_sha256"] not in clause:
                problems.append(f"PACKAGE.md {clause_name} clause does not "
                                f"quote plan_sha256 {spec['plan_sha256']}")
            if f"writes {spec['files']} files" not in clause:
                problems.append(f"PACKAGE.md {clause_name} clause does not "
                                f"quote 'writes {spec['files']} files'")
            if other["plan_id"] in clause or other["plan_sha256"] in clause:
                problems.append(f"PACKAGE.md {clause_name} clause carries the "
                                f"{other_name} bundle's values")

        # No plan hash or plan ID outside the recorded pair, in any doc.
        known_hashes = {spec["plan_sha256"].lower()
                        for spec in self.evidence["bundles"].values()}
        known_ids = {spec["plan_id"].lower()
                     for spec in self.evidence["bundles"].values()}
        # Every 64-hex value in every doc must be one of the two recorded
        # plan hashes. The evidence bullet puts each hash on its own line, so
        # a sweep scoped to lines mentioning "plan" would miss exactly the
        # form the docs use (and let a stale or artifact hash back in).
        for name, path in DOCS.items():
            for lineno, line in enumerate(
                    path.read_text(encoding="utf-8").splitlines(), 1):
                for digest in HEX64.findall(line):
                    if digest.lower() not in known_hashes:
                        problems.append(
                            f"{name}:{lineno}: unrecorded plan hash "
                            f"{digest}: {line.strip()}")
                for plan_id in PLAN16.findall(line):
                    if plan_id.lower() not in known_ids:
                        problems.append(
                            f"{name}:{lineno}: unrecorded plan id "
                            f"{plan_id}: {line.strip()}")

        if "airplay-owner-override hard/h1" not in bullet:
            problems.append("PACKAGE.md lost the owner `airplay-owner-override` "
                            "hard/H1 claim")
        if problems:
            self.fail("\n".join(problems))

    def test_status_counts_match_evidence(self) -> None:
        text = DOCS["status"].read_text(encoding="utf-8")
        rows = COUNT_ROW.findall(text)
        self.assertEqual(
            len(rows), 1,
            "STATUS.md must carry exactly one '<n> files normal / <m> owner' "
            f"claim; found {len(rows)}: {rows}")
        self.assertEqual(
            (int(rows[0][0]), int(rows[0][1])),
            (self.evidence["bundles"]["airplay"]["files"],
             self.evidence["bundles"]["airplay-owner-override"]["files"]))

    def test_docs_drop_stale_classification_wording(self) -> None:
        problems = []
        for name, path in DOCS.items():
            for finding in stale_wording(path.read_text(encoding="utf-8")):
                problems.append(f"{name}: stale {finding}")
        if problems:
            self.fail("\n".join(problems))

    def test_docs_keep_d1_honesty_qualifiers(self) -> None:
        # Scoped to the evidence bullet: a qualifier parked elsewhere in the
        # file would leave the quoted hashes reading like artifact evidence.
        bullet = evidence_bullet(
            DOCS["package"].read_text(encoding="utf-8"))
        readme = squash(DOCS["package_readme"].read_text(encoding="utf-8"))
        version = self.evidence["manager_version"]
        problems = []
        for phrase in ("fixture-payload", "not pinned",
                       "smoke bundle is unsigned"):
            if phrase not in bullet:
                problems.append(
                    f"PACKAGE.md evidence bullet lost the D1 qualifier "
                    f"{phrase!r}")
        if f"manager {version}" not in bullet:
            problems.append(
                f"PACKAGE.md evidence bullet no longer names manager {version}")
        if f"manager {version}" not in readme:
            problems.append(f"package/README.md no longer names manager {version}")
        if problems:
            self.fail("\n".join(problems))

    def test_stale_wording_detector_catches_wrapped_forms(self) -> None:
        """The detector itself must reject the ee7ca33 wrappings, not just a
        single-line literal."""
        for name, snippet in STALE_FORMS.items():
            self.assertTrue(stale_wording(snippet),
                            f"detector missed the stale claim in {name}")
        for name, snippet in FIXED_FORMS.items():
            self.assertEqual(stale_wording(snippet), [],
                             f"detector rejects the fixed wording in {name}")

    def test_ee7ca33_docs_fail_the_stale_wording_check(self) -> None:
        """Historical regression: the docs this phase replaces must trip the
        detector for the H1 reason. Skipped only when the object is absent
        (shallow or exported tree)."""
        findings: dict[str, list[str]] = {}
        for name, path in DOCS.items():
            rel = path.relative_to(REPO).as_posix()
            result = subprocess.run(
                ["git", "show", f"{STALE_BASELINE}:{rel}"],
                cwd=REPO, capture_output=True, text=True,
            )
            if result.returncode != 0:
                self.skipTest(
                    f"git object {STALE_BASELINE}:{rel} unavailable "
                    f"({result.stderr.strip().splitlines()[:1]})")
            findings[name] = stale_wording(result.stdout)
        package = [f for f in findings["package"]
                   if f.startswith("no-H1 claim")]
        self.assertTrue(
            package,
            f"{STALE_BASELINE}:PACKAGE.md did not trip the no-H1 detector: "
            f"{findings['package']}")
        self.assertTrue(
            findings["package_readme"],
            f"{STALE_BASELINE}:package/README.md did not trip the "
            "classification detector")


def main(argv: list[str]) -> int:
    global OPTIONS
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--build-manager", action="store_true",
                        help="build scourge-pkg from source before planning")
    parser.add_argument("--pkg-bin", default=os.environ.get("SCOURGE_PKG_BIN"),
                        help="existing scourge-pkg binary (default: "
                             "$SCOURGE_PKG_BIN)")
    OPTIONS = parser.parse_args(argv)
    unittest.main(argv=[sys.argv[0]], verbosity=2)
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
