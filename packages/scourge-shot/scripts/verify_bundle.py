#!/usr/bin/env python3
# SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
# SPDX-License-Identifier: AGPL-3.0-only
"""Offline checks for the scourge-shot schema-2 bundle.

This is the package's local gate, not a replacement for the manager's plan.
It verifies the manifest/payload hashes, the package-owned destination and the
prior-state shape so a broken bundle fails on the build host before it reaches
the car.
"""

from __future__ import annotations

import argparse
import hashlib
import json
import re
import sys
from pathlib import Path

ID_RE = re.compile(r"^(?!.*\.\.)[a-z0-9][a-z0-9.-]{0,63}$")
LINEAGE_RE = re.compile(r"^(?!.*\.\.)(?!.*\.$)[a-z0-9][a-z0-9._-]{0,127}$")
SHA_RE = re.compile(r"^[0-9a-f]{64}$")
TOP_KEYS = {
    "schema", "id", "version", "class", "display_name", "description",
    "firmware", "arch", "manager_min", "protected", "removable",
    "requires_reboot", "default_install", "lineage", "scope", "payload",
    "files", "operations", "services", "permissions", "data", "ui",
    "relations", "system_changes", "adopt", "validation",
}
PAYLOAD_KEYS = {"path", "sha256", "size"}
FILE_KEYS = {
    "payload", "destination", "sha256", "size", "mode", "uid", "gid",
    "prior", "preserve_xattrs",
}
CLASSES = {"app", "mod", "runtime", "task", "platform"}
SCOPES = {"package", "system"}
VALIDATION_LEVELS = {
    "unvalidated", "offline-validated", "offline-only", "offline",
    "vm-validated", "vm", "car-validated", "car", "wip",
}


class BundleError(Exception):
    pass


def fail(message: str) -> None:
    raise BundleError(message)


def relative_payload(value: object, label: str) -> str:
    if not isinstance(value, str) or not value:
        fail(f"{label}: payload path must be a non-empty string")
    if value.startswith("/") or "\\" in value:
        fail(f"{label}: payload path must be relative: {value!r}")
    parts = value.split("/")
    if any(part in ("", ".", "..") for part in parts):
        fail(f"{label}: unsafe payload path: {value!r}")
    return value


def load_manifest(root: Path) -> dict:
    path = root / "manifest.json"
    if not path.is_file():
        fail(f"missing manifest: {path}")
    try:
        manifest = json.loads(path.read_text())
    except json.JSONDecodeError as exc:
        fail(f"manifest is not valid JSON: {exc}")
    if not isinstance(manifest, dict):
        fail("manifest must be a JSON object")
    unknown = set(manifest) - TOP_KEYS
    if unknown:
        fail(f"manifest has unknown fields: {sorted(unknown)}")
    if manifest.get("schema") != 2:
        fail("manifest schema must be 2")
    package_id = manifest.get("id")
    if not isinstance(package_id, str) or not ID_RE.fullmatch(package_id):
        fail(f"invalid package id: {package_id!r}")
    if not isinstance(manifest.get("version"), str) or not manifest["version"]:
        fail("manifest version must be a non-empty string")
    lineage = manifest.get("lineage")
    if not isinstance(lineage, str) or not LINEAGE_RE.fullmatch(lineage):
        fail(f"invalid lineage: {lineage!r}")
    if manifest.get("class", "app") not in CLASSES:
        fail(f"invalid class: {manifest.get('class')!r}")
    if manifest.get("scope") not in SCOPES:
        fail(f"invalid scope: {manifest.get('scope')!r}")
    for key in ("protected", "removable", "requires_reboot", "default_install"):
        if key in manifest and not isinstance(manifest[key], bool):
            fail(f"{key} must be a boolean")
    for key in ("firmware", "arch"):
        value = manifest.get(key)
        if not isinstance(value, list) or not value or not all(
            isinstance(item, str) and item for item in value
        ):
            fail(f"{key} must be a non-empty list of strings")
    validation = manifest.get("validation")
    if validation is not None:
        if not isinstance(validation, dict):
            fail("validation must be an object")
        level = validation.get("level", "unvalidated")
        if level not in VALIDATION_LEVELS:
            fail(f"invalid validation level: {level!r}")
    return manifest


def sha256_file(path: Path) -> str:
    digest = hashlib.sha256()
    with path.open("rb") as handle:
        for chunk in iter(lambda: handle.read(1024 * 1024), b""):
            digest.update(chunk)
    return digest.hexdigest()


def verify(root: Path, write: bool) -> dict:
    root = root.resolve()
    manifest = load_manifest(root)
    package_id = manifest["id"]

    payload_specs = manifest.get("payload")
    if not isinstance(payload_specs, list) or not payload_specs:
        fail("payload must be a non-empty list")
    files = manifest.get("files")
    if not isinstance(files, list) or not files:
        fail("files must be a non-empty list")

    actual: dict[str, dict] = {}
    payload_root = root / "payload"
    if not payload_root.is_dir():
        fail(f"missing payload directory: {payload_root}")
    for path in sorted(payload_root.rglob("*")):
        if path.is_symlink():
            fail(f"payload must not contain symlinks: {path}")
        if path.is_dir():
            continue
        relative = path.relative_to(payload_root).as_posix()
        actual[relative] = {
            "path": relative,
            "sha256": sha256_file(path),
            "size": path.stat().st_size,
        }

    listed: dict[str, dict] = {}
    for index, spec in enumerate(payload_specs):
        label = f"payload[{index}]"
        if not isinstance(spec, dict):
            fail(f"{label} must be an object")
        unknown = set(spec) - PAYLOAD_KEYS
        if unknown:
            fail(f"{label} has unknown fields: {sorted(unknown)}")
        relative = relative_payload(spec.get("path"), label)
        if relative in listed:
            fail(f"{label}: duplicate payload path: {relative}")
        if relative not in actual:
            fail(f"{label}: missing payload file: {relative}")
        size = spec.get("size")
        if not isinstance(size, int) or size < 0 or size > 64 * 1024 * 1024:
            fail(f"{label}: invalid size")
        digest = spec.get("sha256")
        if not isinstance(digest, str) or not SHA_RE.fullmatch(digest):
            fail(f"{label}: invalid sha256")
        listed[relative] = spec

    missing = set(actual) - set(listed)
    if missing:
        fail(f"payload files not listed in the manifest: {sorted(missing)}")

    for relative, spec in listed.items():
        item = actual[relative]
        if write:
            spec["sha256"] = item["sha256"]
            spec["size"] = item["size"]
        elif spec["sha256"] != item["sha256"] or spec["size"] != item["size"]:
            fail(f"payload hash/size is stale for {relative}; run --write")

    file_payloads: dict[str, int] = {}
    prefix = f"/app/share/scourge/packages/{package_id}/"
    for index, spec in enumerate(files):
        label = f"files[{index}]"
        if not isinstance(spec, dict):
            fail(f"{label} must be an object")
        unknown = set(spec) - FILE_KEYS
        if unknown:
            fail(f"{label} has unknown fields: {sorted(unknown)}")
        relative = relative_payload(spec.get("payload"), label)
        if relative not in listed:
            fail(f"{label}: payload is not declared: {relative}")
        file_payloads[relative] = file_payloads.get(relative, 0) + 1
        destination = spec.get("destination")
        if not isinstance(destination, str) or not destination.startswith(prefix):
            fail(f"{label}: destination must be under {prefix}")
        if any(part in ("", ".", "..") for part in destination.lstrip("/").split("/")):
            fail(f"{label}: unsafe destination: {destination!r}")
        if write:
            spec["size"] = listed[relative]["size"]
            spec["sha256"] = listed[relative]["sha256"]
        if spec.get("size") != listed[relative]["size"]:
            fail(f"{label}: size does not match the payload")
        if spec.get("sha256") != listed[relative]["sha256"]:
            fail(f"{label}: sha256 does not match the payload")
        mode = spec.get("mode", 0o644)
        if not isinstance(mode, int) or not 0 <= mode <= 0o7777:
            fail(f"{label}: invalid mode")
        prior = spec.get("prior", {"kind": "absent"})
        if not isinstance(prior, dict):
            fail(f"{label}: prior must be an object")
        kind = prior.get("kind")
        if kind not in {"absent", "sha256", "installed"}:
            fail(f"{label}: unknown prior kind: {kind!r}")
        if kind == "absent" and set(prior) != {"kind"}:
            fail(f"{label}: absent prior takes no extra fields")
        if kind == "sha256":
            value = prior.get("value")
            if not isinstance(value, str) or not SHA_RE.fullmatch(value):
                fail(f"{label}: sha256 prior needs a lowercase sha256 value")

    for relative, count in file_payloads.items():
        if count != 1:
            fail(f"payload is installed {count} times: {relative}")

    if write:
        for spec in files:
            item = actual[spec["payload"]]
            spec["sha256"] = item["sha256"]
            spec["size"] = item["size"]
        (root / "manifest.json").write_text(json.dumps(manifest, indent=2) + "\n")

    return {
        "ok": True,
        "id": package_id,
        "version": manifest["version"],
        "class": manifest.get("class", "app"),
        "scope": manifest["scope"],
        "payloads": len(listed),
        "files": len(files),
        "validation": (manifest.get("validation") or {}).get("level", "unvalidated"),
    }


def main(argv: list[str]) -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--dir", type=Path, default=Path(__file__).resolve().parents[1])
    parser.add_argument("--write", action="store_true", help="refresh hashes/sizes")
    parser.add_argument("--json", action="store_true")
    args = parser.parse_args(argv)
    try:
        result = verify(args.dir, args.write)
    except BundleError as exc:
        if args.json:
            print(json.dumps({"ok": False, "error": str(exc)}, indent=2))
        print(f"bundle error: {exc}", file=sys.stderr)
        return 1
    if args.json:
        print(json.dumps(result, indent=2, sort_keys=True))
    else:
        print(
            f"bundle ok: {result['id']} {result['version']} "
            f"({result['payloads']} payload, {result['files']} file)"
        )
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
