#!/usr/bin/env python3
# SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
# SPDX-License-Identifier: AGPL-3.0-only
"""Check the Battery carry set: exactly the first-party files, nothing else.

`tools/battery/CARRY_MANIFEST.json` is the reviewed list of first-party files
the release lane may carry for the Battery package: the daemon source, the
shared telemetry feed header, the package lane, the adapter QML, the unit,
the vendor pin, the priors, the catalog generator and catalog, the tests, the
release tools, the contract schemas and the licence/notice/agent/platform
documents.

This gate answers three questions with one PASS/FAIL line:

1. **Exactly.** Every listed file exists, is tracked, and hashes to the
   sha256/size the manifest records; every tracked file inside the declared
   roots is listed. A missing entry, a stale hash, an extra tracked file or a
   carried file that is not tracked is a failure.
2. **Never OEM.** `input/`, `work/`, `out/`, `third_party/`, the grandfathered
   OEM HomeScreen QML, the legacy `backup/` copies, the legacy patch scripts,
   captures, keys/seeds, logs and images are never carried. Content markers
   for vendor/OEM bytes are rejected too.
3. **Never personal.** No private keys, seed material, absolute personal
   paths or host home directories.

The manifest is regenerated, never hand-edited:

    python3 tools/battery/publish_check.py --manifest tools/battery/CARRY_MANIFEST.json --write

Exit codes: 0 = PASS, 1 = FAIL (findings printed), 2 = usage.
"""

from __future__ import annotations

import argparse
import hashlib
import json
import re
import subprocess
import sys
from pathlib import Path
from typing import Any, Callable

REPO = Path(__file__).resolve().parents[2]
DEFAULT_MANIFEST = Path(__file__).resolve().parent / "CARRY_MANIFEST.json"
SELF_NAME = "CARRY_MANIFEST.json"
HEX64_RE = re.compile(r"^[0-9a-f]{64}$")
MAX_SCAN_BYTES = 4 * 1024 * 1024

# Directories whose every tracked file must be listed. An unlisted tracked
# file under one of these is an "extra" carry, which is exactly the mistake
# this gate exists to catch.
DEFAULT_ROOTS = (
    "tools/battery",
    "packages/battery/src",
    "packages/battery/package",
    "packages/battery/artifacts/assets/battery",
)

# First-party files outside those roots: the package docs, the licence, the
# agent rules, the platform contract and the two contract schemas.
DEFAULT_EXTRA_FILES = (
    "AGENTS.md",
    "LICENSE",
    "docs/25-package-platform.md",
    "packages/battery/README.md",
    "packages/battery/SPEC.md",
    "packages/common/power_telemetry_feed.h",
    "packages/manager/contract/adoption-catalog-v2.schema.json",
    "packages/manager/contract/manifest-v2.schema.json",
)

# Paths that are never carried, even if a future root would include them.
FORBIDDEN_PREFIXES = (
    "input/",
    "work/",
    "out/",
    "binroot/",
    "third_party/",
    "config/",
    "captures/",
    "car-assets/",
    "packages/battery/backup/",
    "packages/battery/artifacts/qml/",
    "packages/battery/scripts/",
    "tools/car-assets/captures/",
    "tools/car-assets/car-assets/",
    "tools/vm/runs/",
)
FORBIDDEN_SUFFIXES = (".te2", ".tar.gz", ".img", ".iso", ".log", ".key",
                      ".pem", ".pub")
FORBIDDEN_PATH_PARTS = ("QHMI_HomeScreenMain_Advanced",)

# Content markers: bytes that only OEM/vendor material carries.
OEM_MARKERS = (
    b"LG Electronics",
    b"Copyright (C) 2020",
)
ELF_MAGIC = b"\x7fELF"
PRIVATE_KEY_RE = re.compile(rb"-----BEGIN [A-Z ]*PRIVATE KEY-----")
SEED_RE = re.compile(rb"seed-hex[\s=]+[0-9a-f]{64}")
HOST_HOME_RE = re.compile(rb"/(?:home|Users)/([A-Za-z0-9._-]+)[/\\\\\"'\s]")
HOST_HOME_ALLOW = {b"root", b"car", b".ssh", b"72x72", b"99x99"}
# This gate names its own patterns, exactly like scripts/policy_check.py. It is
# the one file whose content scan would only ever match the table itself; the
# path, tracked-set and hash checks still apply to it.
CONTENT_SCAN_ALLOW = ("tools/battery/publish_check.py",)

ROLE_RULES: tuple[tuple[str, Callable[[str], bool]], ...] = (
    ("release-tool", lambda path: path.startswith("tools/battery/")),
    ("shared-header", lambda path: path == "packages/common/power_telemetry_feed.h"),
    ("source", lambda path: path.startswith("packages/battery/src/")),
    ("adapter-qml", lambda path: path.startswith((
        "packages/battery/package/component/",
        "packages/battery/package/HomeScreen/"))),
    ("unit", lambda path: path == "packages/battery/package/systemd/battery-daemon.service"),
    ("vendor-pin", lambda path: path == "packages/battery/package/vendor_pins.json"),
    ("priors", lambda path: path in {
        "packages/battery/package/legacy_priors.json",
        "packages/battery/package/legacy_assets.json"}),
    ("catalog-generator", lambda path: path in {
        "packages/battery/package/build_legacy_catalog.py",
        "packages/battery/package/refresh_legacy_priors.py"}),
    ("catalog", lambda path: path.startswith("packages/battery/package/legacy_catalog")),
    ("tests", lambda path: "/tests/" in path),
    ("contract-schema", lambda path: path.startswith("packages/manager/contract/")),
    ("assets", lambda path: path.startswith("packages/battery/artifacts/")),
    ("package-docs", lambda path: path in {
        "packages/battery/README.md", "packages/battery/SPEC.md"}),
    ("license", lambda path: path == "LICENSE"),
    ("notice", lambda path: path.rpartition("/")[2] == "NOTICE"),
    ("agents", lambda path: path == "AGENTS.md"),
    ("platform-docs", lambda path: path.startswith("docs/")),
    ("package-lane", lambda path: path.startswith("packages/battery/package/")),
)

DESCRIPTION = (
    "First-party files the unsigned Battery release lane carries. Regenerate "
    "with publish_check.py --write; never hand-edit. The manifest itself is "
    "metadata and is not an entry."
)


class CheckError(RuntimeError):
    """The manifest cannot be used."""


def sha256_file(path: Path) -> str:
    digest = hashlib.sha256()
    with path.open("rb") as handle:
        for chunk in iter(lambda: handle.read(1024 * 1024), b""):
            digest.update(chunk)
    return digest.hexdigest()


def role_for(path: str) -> str:
    for role, matches in ROLE_RULES:
        if matches(path):
            return role
    return "other"


def git_tracked() -> set[str]:
    result = subprocess.run(["git", "-C", str(REPO), "ls-files", "-z"],
                            capture_output=True, text=True)
    if result.returncode != 0:
        raise CheckError(f"git ls-files failed: {result.stderr.strip()}")
    return {path for path in result.stdout.split("\0") if path}


def check_entry_path(path: str) -> list[str]:
    findings: list[str] = []
    if not path or path.startswith("/") or path.startswith("\\"):
        findings.append(f"{path!r} — entry paths are repo-relative, never absolute")
        return findings
    if re.match(r"^[A-Za-z]:", path):
        findings.append(f"{path!r} — entry paths are repo-relative, never a drive")
        return findings
    parts = path.split("/")
    if any(part in ("", ".", "..") for part in parts):
        findings.append(f"{path!r} — entry path has an empty, dot or parent component")
        return findings
    if path.rpartition("/")[2] == SELF_NAME:
        findings.append(f"{path!r} — the carry manifest cannot carry itself")
        return findings
    for prefix in FORBIDDEN_PREFIXES:
        if path.startswith(prefix):
            findings.append(f"{path!r} — never carried ({prefix})")
    for suffix in FORBIDDEN_SUFFIXES:
        if path.endswith(suffix):
            findings.append(f"{path!r} — never carried ({suffix})")
    for part in FORBIDDEN_PATH_PARTS:
        if part in path:
            findings.append(f"{path!r} — OEM HomeScreen artifact")
    return findings


def check_content(path: str, data: bytes) -> list[str]:
    findings: list[str] = []
    if data.startswith(ELF_MAGIC):
        findings.append(f"{path} — executable bytes are not carried")
        return findings
    if len(data) > MAX_SCAN_BYTES:
        findings.append(f"{path} — file is too large to review ({len(data)} bytes)")
        return findings
    if b"\x00" in data[:8192]:
        # A binary asset (the package icons). Its path rules are the gate.
        return findings
    if PRIVATE_KEY_RE.search(data):
        findings.append(f"{path} — private key material")
    if SEED_RE.search(data):
        findings.append(f"{path} — signing seed material")
    for marker in OEM_MARKERS:
        if marker in data:
            findings.append(f"{path} — OEM content marker {marker!r}")
    for match in HOST_HOME_RE.findall(data):
        if match not in HOST_HOME_ALLOW:
            findings.append(f"{path} — personal home path under /{match.decode('utf-8', 'replace')}/")
            break
    return findings


def build_manifest(roots: tuple[str, ...], extra_files: tuple[str, ...],
                   tracked: set[str]) -> dict[str, Any]:
    paths: set[str] = set()
    for root in roots:
        prefix = root.rstrip("/") + "/"
        for path in tracked:
            if path.startswith(prefix) or path == root:
                if path.rpartition("/")[2] == SELF_NAME:
                    continue
                paths.add(path)
    for path in extra_files:
        if path in tracked and path.rpartition("/")[2] != SELF_NAME:
            paths.add(path)
    entries = []
    for path in sorted(paths):
        file = REPO / path
        entries.append({
            "path": path,
            "role": role_for(path),
            "sha256": sha256_file(file),
            "size": file.stat().st_size,
        })
    return {
        "schema": 1,
        "package": "battery",
        "description": DESCRIPTION,
        "roots": list(roots),
        "extra_files": list(extra_files),
        "entries": entries,
        "notes": {
            "never_carried": [
                "input/", "work/", "out/", "binroot/", "third_party/",
                "config/", "packages/battery/backup/",
                "packages/battery/artifacts/qml/",
                "packages/battery/scripts/",
                "tools/car-assets/captures/", "tools/vm/runs/",
                "any QHMI_HomeScreenMain_Advanced artifact, capture, log, "
                "key or seed",
            ],
            "absent_in_this_tree": [
                "SECURITY.md",
            ],
            "release_tools": [
                "tools/battery/pack_bundle.py",
                "tools/battery/verify_release.py",
                "tools/battery/build_release.py",
                "tools/battery/publish_check.py",
                "tools/battery/tests/test_release.py",
            ],
        },
    }


def load_manifest(path: Path) -> dict[str, Any]:
    try:
        manifest = json.loads(path.read_text(encoding="utf-8"))
    except FileNotFoundError as exc:
        raise CheckError(f"carry manifest missing: {path}") from exc
    except (OSError, UnicodeDecodeError, json.JSONDecodeError) as exc:
        raise CheckError(f"invalid carry manifest {path}: {exc}") from exc
    if not isinstance(manifest, dict):
        raise CheckError("carry manifest is not an object")
    if manifest.get("schema") != 1:
        raise CheckError("carry manifest schema is not 1")
    if manifest.get("package") != "battery":
        raise CheckError("carry manifest is not the battery package")
    roots = manifest.get("roots")
    if not isinstance(roots, list) or not all(isinstance(root, str) for root in roots):
        raise CheckError("carry manifest roots are invalid")
    extra = manifest.get("extra_files", [])
    if not isinstance(extra, list) or not all(isinstance(item, str) for item in extra):
        raise CheckError("carry manifest extra_files are invalid")
    entries = manifest.get("entries")
    if not isinstance(entries, list) or not entries:
        raise CheckError("carry manifest has no entries")
    return manifest


def check(manifest: dict[str, Any], tracked: set[str]) -> tuple[list[str], dict[str, Any]]:
    findings: list[str] = []
    roots = tuple(manifest["roots"])
    entries = manifest["entries"]
    seen: dict[str, dict[str, Any]] = {}
    for entry in entries:
        if not isinstance(entry, dict):
            findings.append("entry is not an object")
            continue
        path = entry.get("path")
        if not isinstance(path, str):
            findings.append(f"entry has no path: {entry!r}")
            continue
        if path in seen:
            findings.append(f"{path} — duplicate entry")
            continue
        seen[path] = entry
        path_findings = check_entry_path(path)
        findings.extend(path_findings)
        digest = entry.get("sha256")
        size = entry.get("size")
        if not isinstance(digest, str) or not HEX64_RE.fullmatch(digest):
            findings.append(f"{path} — entry has no 64-hex sha256")
        if not isinstance(size, int) or size < 0:
            findings.append(f"{path} — entry has no valid size")
        if path_findings:
            # Never resolve an unsafe entry against the filesystem.
            continue
        file = REPO / path
        if not file.is_file():
            findings.append(f"{path} — missing file")
            continue
        if path not in tracked:
            findings.append(f"{path} — carried file is not tracked")
        actual_size = file.stat().st_size
        if actual_size != size:
            findings.append(f"{path} — size {actual_size} != manifest {size}")
        actual = sha256_file(file)
        if actual != digest:
            findings.append(f"{path} — sha256 {actual} != manifest {digest}")
        if path not in CONTENT_SCAN_ALLOW:
            findings.extend(check_content(path, file.read_bytes()))
    expected: set[str] = set()
    for root in roots:
        prefix = root.rstrip("/") + "/"
        for path in tracked:
            if (path.startswith(prefix) or path == root) \
                    and path.rpartition("/")[2] != SELF_NAME:
                expected.add(path)
    extras = set(manifest.get("extra_files", []))
    for path in sorted(extras):
        if path not in tracked:
            findings.append(f"{path} — declared extra file is not tracked")
        elif path.rpartition("/")[2] == SELF_NAME:
            findings.append(f"{path} — the carry manifest cannot carry itself")
        else:
            expected.add(path)
    for path in sorted(expected - set(seen)):
        findings.append(f"{path} — extra tracked file is not in the carry set")
    for path in sorted(set(seen) - expected):
        findings.append(f"{path} — entry is outside every declared root")
    stats = {
        "entries": len(seen),
        "roots": len(roots),
        "extra_files": len(extras),
        "tracked_expected": len(expected),
        "bytes": sum(entry.get("size", 0) for entry in seen.values()
                     if isinstance(entry.get("size"), int)),
        "roles": sorted({str(entry.get("role")) for entry in seen.values()}),
    }
    return findings, stats


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(
        description="Check the Battery carry set against its manifest."
    )
    parser.add_argument("--manifest", default=str(DEFAULT_MANIFEST))
    parser.add_argument("--write", action="store_true",
                        help="regenerate hashes/sizes/roles from the tracked tree")
    parser.add_argument("--json", action="store_true",
                        help="print the findings as JSON")
    args = parser.parse_args(argv)

    manifest_path = Path(args.manifest)
    try:
        tracked = git_tracked()
        if args.write:
            existing_roots: tuple[str, ...] = DEFAULT_ROOTS
            existing_extra: tuple[str, ...] = DEFAULT_EXTRA_FILES
            if manifest_path.is_file():
                try:
                    existing = load_manifest(manifest_path)
                    existing_roots = tuple(existing["roots"])
                    existing_extra = tuple(existing.get("extra_files", []))
                except CheckError:
                    existing_roots = DEFAULT_ROOTS
                    existing_extra = DEFAULT_EXTRA_FILES
            manifest = build_manifest(existing_roots, existing_extra, tracked)
            manifest_path.parent.mkdir(parents=True, exist_ok=True)
            manifest_path.write_text(
                json.dumps(manifest, indent=2, sort_keys=True) + "\n",
                encoding="utf-8",
            )
        manifest = load_manifest(manifest_path)
        findings, stats = check(manifest, tracked)
    except CheckError as exc:
        print(f"publish_check: FAIL — {exc}", file=sys.stderr)
        return 2
    if args.json:
        print(json.dumps({"findings": findings, "stats": stats}, indent=2,
                         sort_keys=True))
    for finding in findings:
        print(f"publish_check: {finding}")
    if findings:
        print(f"publish_check: FAIL — {len(findings)} finding(s) across "
              f"{stats['entries']} entries")
        return 1
    print(f"publish_check: PASS — {stats['entries']} first-party entries "
          f"({stats['bytes']} bytes, {len(stats['roles'])} roles) across "
          f"{stats['roots']} roots; none OEM, none personal")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
