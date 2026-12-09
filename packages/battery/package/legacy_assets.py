#!/usr/bin/env python3
# SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
# SPDX-License-Identifier: AGPL-3.0-only
"""Owner-provided legacy Battery asset intake. No car, no SSH, no network.

`legacy_assets.json` is the tracked contract. Each entry names one legacy
payload member with its logical relative `path`, the environment variable the
owner uses to supply their own local copy (`env`), the pinned
`sha256`/`size`/`mode`, the `capture_status` and the `set_source`.

Subcommands:

  validate   Validate the manifest and cross-check every pin against
             `legacy_priors.json` / `vendor_pins.json`. Reads no asset.
  check      validate, then verify the assets the environment supplies. A
             missing required asset or any hash/size/mode mismatch is a hard
             failure; capture-pending assets that are not supplied stay
             pending.
  record     check, then write one report JSON into `--out DIR`. The report is
             written only when the intake is clean, and the directory must lie
             outside the repository.

The tool never shells out, never opens a socket and never writes anywhere but
the single report file inside `--out DIR`, so it cannot read from the car.
Pins are always cross-checked against this package's own `legacy_priors.json`
and `vendor_pins.json`, even when `--manifest` names another file.
"""

from __future__ import annotations

import argparse
import hashlib
import json
import os
import re
import stat
import sys
from pathlib import Path
from typing import Any

PACKAGE = Path(__file__).resolve().parent
REPO = PACKAGE.parents[2]
DEFAULT_MANIFEST = PACKAGE / "legacy_assets.json"
DEFAULT_PRIORS = PACKAGE / "legacy_priors.json"
DEFAULT_VENDOR_PINS = PACKAGE / "vendor_pins.json"
REPORT_NAME = "legacy_assets_report.json"

CAPTURE_STATUSES = ("owner-provided", "installer-prior", "vendor-pin",
                    "capture-pending", "lab-only")
SET_SOURCE_RE = re.compile(
    r"^(?:capture-pending|(?:owner-asset|legacy-installer):[0-9a-f]{64})$")
ENV_RE = re.compile(r"^BATTERY_LEGACY_[A-Z0-9_]+$")
SHA256_RE = re.compile(r"^[0-9a-f]{64}$")
OCTAL_RE = re.compile(r"^0?[0-7]{3,4}$")
# A tracked manifest carries logical, relative names. Absolute user-profile
# paths are personal data, so the tool refuses a manifest that contains one.
HOST_PATH_RE = re.compile("/" + "(?:home|Users|var/folders)" + "/")
REMOTE_RE = re.compile(r"://|^ssh:|^[^/\\]*@[^/\\]*:")


def sha256_path(path: Path) -> str:
    digest = hashlib.sha256()
    with path.open("rb") as handle:
        for chunk in iter(lambda: handle.read(1024 * 1024), b""):
            digest.update(chunk)
    return digest.hexdigest()


def parse_mode(value: Any) -> int | None:
    if isinstance(value, bool):
        return None
    if isinstance(value, int):
        return value & 0o7777
    if not isinstance(value, str) or not OCTAL_RE.match(value):
        return None
    return int(value, 8)


def mode_text(mode: int) -> str:
    return f"0{mode:03o}"


def read_json(path: Path) -> dict[str, Any]:
    data = json.loads(path.read_text())
    if not isinstance(data, dict):
        raise ValueError(f"{path.name}: top level must be an object")
    return data


def host_path_lines(text: str) -> list[int]:
    return [number for number, line in enumerate(text.splitlines(), 1)
            if HOST_PATH_RE.search(line)]


def resolve_pin(entry: dict[str, Any], priors: dict[str, Any],
                vendor_pins: dict[str, Any]) -> tuple[dict[str, Any] | None,
                                                      list[str]]:
    """The accepted pins for one asset, plus its pin findings."""
    ident = str(entry.get("id") or "<unnamed>")
    source = entry.get("pin_source")
    sha = entry.get("sha256")
    size = entry.get("size")
    mode = parse_mode(entry.get("mode"))
    findings: list[str] = []
    if source == "none":
        if any(value is not None for value in (sha, size, entry.get("mode"))):
            findings.append(f"{ident}: pin_source 'none' but a pin is recorded")
        if entry.get("capture_status") != "capture-pending":
            findings.append(
                f"{ident}: pin_source 'none' requires capture_status "
                f"'capture-pending'")
        return None, findings
    if not isinstance(sha, str) or not SHA256_RE.match(sha):
        findings.append(f"{ident}: sha256 must be 64 lowercase hex characters")
        return None, findings
    if not isinstance(size, int) or isinstance(size, bool) or size <= 0:
        findings.append(f"{ident}: size must be a positive integer")
        return None, findings
    if mode is None:
        findings.append(f"{ident}: mode must be an octal string such as '0755'")
        return None, findings
    variants = [{"sha256": sha, "size": size}]
    if isinstance(source, str) and source.startswith("legacy_priors:"):
        key = source.partition(":")[2]
        entries = (priors.get("files") or {}).get(key) or []
        variants = [
            {"sha256": item["sha256"], "size": item["size"]}
            for item in entries
            if isinstance(item, dict) and not item.get("provisional")
            and isinstance(item.get("sha256"), str)
            and SHA256_RE.match(item["sha256"])
            and isinstance(item.get("size"), int) and not isinstance(item["size"], bool)
        ]
        if not variants:
            findings.append(
                f"{ident}: pin_source names no usable non-provisional prior "
                f"{key!r}")
        elif not any(item["sha256"] == sha and item["size"] == size
                     for item in variants):
            findings.append(
                f"{ident}: pin does not match legacy_priors.json entry {key!r}")
    elif isinstance(source, str) and source.startswith("vendor_pins:"):
        key = source.partition(":")[2]
        record = (vendor_pins.get("files") or {}).get(key)
        if not isinstance(record, dict):
            findings.append(f"{ident}: pin_source names unknown vendor pin {key!r}")
        else:
            if record.get("sha256") != sha or record.get("size") != size:
                findings.append(
                    f"{ident}: pin does not match vendor_pins.json entry {key!r}")
            vendor_mode = parse_mode(record.get("mode"))
            if vendor_mode is not None and vendor_mode != mode:
                findings.append(
                    f"{ident}: mode does not match vendor_pins.json entry {key!r}")
    elif source != "inline":
        findings.append(f"{ident}: unknown pin_source {source!r}")
    return {"sha256": sha, "size": size, "mode": mode,
            "variants": variants}, findings


def known_pins(priors: dict[str, Any], historical: list[Any]) -> dict[str, list[dict[str, int | str]]]:
    """Accepted (sha256, size) pairs for explicit set members."""
    accepted: dict[str, list[dict[str, int | str]]] = {}
    for key, entries in (priors.get("files") or {}).items():
        if not isinstance(entries, list):
            continue
        accepted[key] = [
            {"sha256": item["sha256"], "size": item["size"]}
            for item in entries
            if isinstance(item, dict) and not item.get("provisional")
            and isinstance(item.get("sha256"), str)
            and SHA256_RE.match(item["sha256"])
            and isinstance(item.get("size"), int)
        ]
    for item in historical:
        if not isinstance(item, dict):
            continue
        ident, sha, size = item.get("id"), item.get("sha256"), item.get("size")
        if isinstance(ident, str) and isinstance(sha, str) and SHA256_RE.match(sha) \
                and isinstance(size, int) and not isinstance(size, bool):
            accepted.setdefault(ident, []).append({"sha256": sha, "size": size})
    return accepted


def validate(manifest: dict[str, Any], text: str, priors: dict[str, Any],
             vendor_pins: dict[str, Any]) -> tuple[list[str], dict[str, dict[str, Any]]]:
    findings: list[str] = []
    if manifest.get("schema") != 1:
        findings.append("manifest: schema must be 1")
    for number in host_path_lines(text):
        findings.append(
            f"manifest:{number} — absolute host path in a tracked manifest")
    assets = manifest.get("assets")
    if not isinstance(assets, list) or not assets:
        findings.append("manifest: assets must be a non-empty list")
        assets = []
    pins: dict[str, dict[str, Any]] = {}
    seen: set[str] = set()
    for entry in assets:
        if not isinstance(entry, dict):
            findings.append("manifest: every asset entry must be an object")
            continue
        ident = entry.get("id")
        if not isinstance(ident, str) or not ident:
            findings.append("manifest: every asset needs a non-empty id")
            continue
        if ident in seen:
            findings.append(f"{ident}: duplicate asset id")
            continue
        seen.add(ident)
        path = entry.get("path")
        if not isinstance(path, str) or not path:
            findings.append(f"{ident}: path must be a logical relative name")
        elif (path.startswith("/") or "\\" in path or ":" in path
              or "@" in path or ".." in Path(path).parts):
            findings.append(f"{ident}: path must be a logical relative name")
        env = entry.get("env")
        if not isinstance(env, str) or not ENV_RE.match(env):
            findings.append(
                f"{ident}: env must be an environment variable named "
                f"BATTERY_LEGACY_*")
        status = entry.get("capture_status")
        if status not in CAPTURE_STATUSES:
            findings.append(f"{ident}: unknown capture_status {status!r}")
        if status == "lab-only":
            findings.append(f"{ident}: lab-only entries belong in lab_only")
        set_source = entry.get("set_source")
        if not isinstance(set_source, str) or not SET_SOURCE_RE.match(set_source):
            findings.append(
                f"{ident}: set_source must be capture-pending, "
                f"owner-asset:<sha256> or legacy-installer:<sha256>")
        elif set_source.startswith("owner-asset:") and status != "owner-provided":
            findings.append(
                f"{ident}: an owner-asset set_source requires capture_status "
                f"'owner-provided'")
        elif status == "capture-pending" and set_source != "capture-pending":
            findings.append(
                f"{ident}: a capture-pending asset cannot name a captured "
                f"set_source")
        pin, pin_findings = resolve_pin(entry, priors, vendor_pins)
        findings.extend(pin_findings)
        if pin is not None:
            pins[ident] = pin
            if set_source != f"owner-asset:{pin['sha256']}" \
                    and entry.get("capture_status") == "owner-provided":
                findings.append(
                    f"{ident}: an owner-provided asset pins "
                    f"owner-asset:{pin['sha256']}")
        if entry.get("required") and pin is None:
            findings.append(f"{ident}: a required asset needs a pin")
    if not any(isinstance(entry, dict) and entry.get("required")
               for entry in assets):
        findings.append("manifest: no required asset is declared")

    historical = manifest.get("historical_priors") or []
    if not isinstance(historical, list):
        findings.append("manifest: historical_priors must be a list")
        historical = []
    accepted = known_pins(priors, historical)
    lab_hashes = {
        item["sha256"] for item in (manifest.get("lab_only") or [])
        if isinstance(item, dict) and isinstance(item.get("sha256"), str)
        and SHA256_RE.match(item["sha256"])
    }
    for item in historical:
        if not isinstance(item, dict):
            findings.append("historical_priors: every entry must be an object")
            continue
        artifact = item.get("artifact")
        if not isinstance(artifact, str) or not artifact:
            findings.append("historical_priors: every entry needs an artifact")
        elif artifact.startswith("/") or ".." in Path(artifact).parts:
            findings.append(
                "historical_priors: artifact must be repository-relative")
    for number, item in enumerate(manifest.get("lab_only") or [], 1):
        if not isinstance(item, dict):
            findings.append(f"lab_only[{number}]: entry must be an object")
            continue
        if item.get("production"):
            findings.append(f"lab_only[{number}]: lab evidence is never production")
        sha = item.get("sha256")
        prefix = item.get("sha256_prefix")
        if sha is None and not (isinstance(prefix, str) and prefix):
            findings.append(f"lab_only[{number}]: needs sha256 or sha256_prefix")

    sets = manifest.get("sets")
    if not isinstance(sets, list) or not sets:
        findings.append("manifest: sets must be a non-empty list")
        sets = []
    set_ids: set[str] = set()
    for entry in sets:
        if not isinstance(entry, dict):
            findings.append("manifest: every set entry must be an object")
            continue
        set_id = entry.get("set_id") or "<unnamed>"
        if set_id in set_ids:
            findings.append(f"{set_id}: duplicate set_id")
        set_ids.add(str(set_id))
        if entry.get("capture_status") not in CAPTURE_STATUSES:
            findings.append(f"{set_id}: unknown capture_status")
        set_source = entry.get("set_source")
        if not isinstance(set_source, str) or not SET_SOURCE_RE.match(set_source):
            findings.append(f"{set_id}: invalid set_source")
        elif set_source.startswith(("owner-asset:", "legacy-installer:")) \
                and set_source.partition(":")[2] in lab_hashes:
            findings.append(f"{set_id}: lab-only bytes are never a set_source")
        members = entry.get("members") or {}
        if not isinstance(members, dict):
            findings.append(f"{set_id}: members must be an object")
            members = {}
        for member, spec in members.items():
            if isinstance(spec, list) or (
                    isinstance(spec, dict)
                    and ("any_of" in spec or "sha256_prefix" in spec)):
                findings.append(
                    f"{set_id}: member {member} lists alternatives — sets are "
                    f"explicit, never a hash cross-product")
                continue
            if not isinstance(spec, dict):
                findings.append(f"{set_id}: member {member} must be an object")
                continue
            sha, size = spec.get("sha256"), spec.get("size")
            if not isinstance(sha, str) or not SHA256_RE.match(sha):
                findings.append(f"{set_id}: member {member} needs a full sha256")
                continue
            if not isinstance(size, int) or isinstance(size, bool) or size <= 0:
                findings.append(f"{set_id}: member {member} needs a positive size")
                continue
            if sha in lab_hashes:
                findings.append(f"{set_id}: member {member} is lab-only evidence")
            pins_for = accepted.get(member)
            if pins_for is None:
                findings.append(f"{set_id}: member {member} is not a known component")
            elif not any(item["sha256"] == sha and item["size"] == size
                         for item in pins_for):
                findings.append(
                    f"{set_id}: member {member} is not a recorded prior for that "
                    f"component")
        if entry.get("production"):
            if entry.get("capture_status") == "capture-pending":
                findings.append(
                    f"{set_id}: a capture-pending set cannot become production")
            if set_source == "capture-pending":
                findings.append(
                    f"{set_id}: production requires a captured set_source")
            if not members:
                findings.append(f"{set_id}: production requires explicit members")
        elif not entry.get("blocked_by"):
            findings.append(
                f"{set_id}: a non-production set must document blocked_by")
    return findings, pins


def evaluate(entry: dict[str, Any], pin: dict[str, Any] | None,
             resolve: bool = True) -> tuple[dict[str, Any], list[str]]:
    """Verify one asset against the environment; never writes anything."""
    ident = entry["id"]
    record: dict[str, Any] = {
        "id": ident,
        "path": entry.get("path"),
        "env": entry.get("env"),
        "required": bool(entry.get("required")),
        "capture_status": entry.get("capture_status"),
        "set_source": entry.get("set_source"),
        "expected": None if pin is None else {
            "sha256": pin["sha256"],
            "size": pin["size"],
            "mode": mode_text(pin["mode"]),
        },
        "observed": None,
        "status": "pending" if resolve else "unchecked",
    }
    findings: list[str] = []
    if not resolve:
        return record, findings
    value = os.environ.get(str(entry.get("env")))
    if not value:
        if pin is not None and entry.get("required"):
            findings.append(
                f"{ident}: missing required asset; set {entry.get('env')} to "
                f"your own local copy")
            record["status"] = "failed"
        elif pin is not None:
            record["status"] = "not-supplied"
        return record, findings
    if REMOTE_RE.search(value):
        findings.append(
            f"{ident}: remote sources are not supported; {entry.get('env')} "
            f"must name a local file")
        record["status"] = "failed"
        return record, findings
    path = Path(value).expanduser()
    try:
        resolved = path.resolve(strict=True)
    except (OSError, RuntimeError):
        findings.append(f"{ident}: {entry.get('env')} does not name a file")
        record["status"] = "failed"
        return record, findings
    if not resolved.is_file():
        findings.append(f"{ident}: {entry.get('env')} is not a regular file")
        record["status"] = "failed"
        return record, findings
    observed = {
        "sha256": sha256_path(resolved),
        "size": resolved.stat().st_size,
        "mode": mode_text(stat.S_IMODE(resolved.stat().st_mode)),
    }
    record["observed"] = observed
    if pin is None:
        record["status"] = "captured-local"
        record["promoted"] = False
        return record, findings
    if not any(item["sha256"] == observed["sha256"]
               and item["size"] == observed["size"]
               for item in pin["variants"]):
        findings.append(
            f"{ident}: sha256/size is not a recorded prior for "
            f"{entry.get('id')} (observed {observed['sha256']}/{observed['size']})")
    if observed["mode"] != mode_text(pin["mode"]):
        findings.append(
            f"{ident}: mode mismatch (expected {mode_text(pin['mode'])}, "
            f"observed {observed['mode']})")
    record["status"] = "failed" if findings else "verified"
    return record, findings


def build_report(manifest: dict[str, Any], records: list[dict[str, Any]],
                 findings: list[str]) -> dict[str, Any]:
    summary = {"required": 0, "unchecked": 0, "verified": 0, "captured-local": 0,
               "not-supplied": 0, "pending": 0, "failed": 0}
    for record in records:
        if record["required"]:
            summary["required"] += 1
        summary[record["status"]] = summary.get(record["status"], 0) + 1
    return {
        "schema": 1,
        "generated_by": "packages/battery/package/legacy_assets.py",
        "manifest": "legacy_assets.json",
        "status": "ok" if not findings else "findings",
        "assets": records,
        "sets": [
            {"set_id": entry.get("set_id"),
             "capture_status": entry.get("capture_status"),
             "set_source": entry.get("set_source"),
             "production": bool(entry.get("production"))}
            for entry in manifest.get("sets") or [] if isinstance(entry, dict)
        ],
        "summary": summary,
        "findings": findings,
    }


def run(manifest_path: Path, require_production: bool,
        resolve_assets: bool = True) -> tuple[list[str],
                                             list[dict[str, Any]],
                                             dict[str, Any]]:
    text = manifest_path.read_text()
    manifest = json.loads(text)
    if not isinstance(manifest, dict):
        raise ValueError("manifest top level must be an object")
    priors = read_json(DEFAULT_PRIORS)
    vendor_pins = read_json(DEFAULT_VENDOR_PINS)
    findings, pins = validate(manifest, text, priors, vendor_pins)
    records: list[dict[str, Any]] = []
    for entry in manifest.get("assets") or []:
        if not isinstance(entry, dict) or not isinstance(entry.get("id"), str):
            continue
        record, asset_findings = evaluate(entry, pins.get(entry["id"]),
                                          resolve_assets)
        records.append(record)
        findings.extend(asset_findings)
    if require_production:
        for entry in manifest.get("sets") or []:
            if not isinstance(entry, dict):
                continue
            if not entry.get("production"):
                findings.append(
                    f"{entry.get('set_id')}: {entry.get('capture_status')} — "
                    f"production required")
    return findings, records, manifest


def summarise(records: list[dict[str, Any]]) -> str:
    counts: dict[str, int] = {}
    for record in records:
        counts[record["status"]] = counts.get(record["status"], 0) + 1
    order = ("unchecked", "verified", "captured-local", "not-supplied",
             "pending", "failed")
    parts = [f"{counts[name]} {name}" for name in order if counts.get(name)]
    return ", ".join(parts) if parts else "no assets"


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(
        description="Owner-provided legacy Battery asset intake (no car, no SSH).")
    parser.add_argument("command", choices=("validate", "check", "record"))
    parser.add_argument("--manifest", type=Path, default=DEFAULT_MANIFEST)
    parser.add_argument("--out", type=Path,
                        help="record only: local report directory, outside the repo")
    parser.add_argument("--require-production", action="store_true",
                        help="fail unless every set is a captured production set")
    parser.add_argument("--json", action="store_true", help="print the report as JSON")
    args = parser.parse_args(argv)

    if not args.manifest.is_file():
        print(f"FAIL: manifest missing: {args.manifest}", file=sys.stderr)
        return 2
    if args.command == "record":
        if args.out is None:
            print("FAIL: record needs --out DIR (never the repository)",
                  file=sys.stderr)
            return 2
        out = args.out.expanduser().resolve()
        repo = REPO.resolve()
        if out == repo or repo in out.parents:
            print("FAIL: --out must be outside the repository", file=sys.stderr)
            return 2

    try:
        findings, records, manifest = run(
            args.manifest, args.require_production,
            resolve_assets=args.command in ("check", "record"))
    except (OSError, ValueError, json.JSONDecodeError) as exc:
        print(f"FAIL: {exc}", file=sys.stderr)
        return 2

    report = build_report(manifest, records, findings)
    if args.json:
        print(json.dumps(report, indent=2))
    else:
        print(f"legacy asset intake: {len(records)} asset(s), "
              f"{len(report['sets'])} set(s) — {summarise(records)}")
        for record in records:
            print(f"  {record['id']:<24} {record['status']:<14} "
                  f"{record['capture_status']}")
        for entry in report["sets"]:
            print(f"  set {entry['set_id']}: {entry['capture_status']} "
                  f"(production={str(entry['production']).lower()})")
    if findings:
        for finding in findings:
            print(f"FAIL: {finding}", file=sys.stderr)
        return 1
    if args.command != "record":
        if not args.json:
            print("PASS: legacy asset intake")
        return 0

    payload = json.dumps(report, indent=2) + "\n"
    if host_path_lines(payload):
        print("FAIL: the report would carry an absolute host path; not written",
              file=sys.stderr)
        return 1
    out.mkdir(parents=True, exist_ok=True)
    destination = out / REPORT_NAME
    destination.write_text(payload)
    print(f"PASS: legacy asset intake report written to {destination.name}",
          file=sys.stderr if args.json else sys.stdout)
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
