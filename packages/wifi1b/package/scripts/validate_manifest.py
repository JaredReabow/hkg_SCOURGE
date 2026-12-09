#!/usr/bin/env python3
# SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
# SPDX-License-Identifier: AGPL-3.0-only
"""Local schema-2 shape validator used by the build and tests.

This mirrors the mechanically checkable rules in the manager's
`Manifest::from_json`/`validate` path so the bundle can be checked offline
before the schema-2 manager is on main. The real Rust parser remains the
authority; see the package README and the build/test report.
"""
from __future__ import annotations

import json
import re
import sys
from pathlib import Path

ID_RE = re.compile(r"^[a-z0-9][a-z0-9.-]{0,63}$")
LINEAGE_RE = re.compile(r"^[a-z0-9][a-z0-9.-]*(\.[a-z0-9][a-z0-9.-]*)+$")
CAP_RE = re.compile(r"^[a-z0-9][a-z0-9.-]*(\.[a-z0-9][a-z0-9.-]*)*$")
HEX_RE = re.compile(r"^[0-9a-f]{64}$")
CLASSES = {"app", "mod", "runtime", "task", "platform"}
SCOPES = {"package", "system"}
CHANGE_KINDS = {
    "account-ensure", "account-rename", "data-move", "unit-replace",
    "vendor-copy", "preserve-and-replace", "qml-replace", "file-retire",
    "home-ui-refresh", "wifi-namespace-migrate",
}
PROTECTED = {
    "/app/bin/AppUpgrade", "/app/bin/AppScomoDM", "/app/bin/AppDMClient",
    "/app/bin/AppLauncher", "/etc/smack_setup.sh", "/etc/smack_permissive",
}
ALLOWED_PREFIXES = ("/app/", "/etc/", "/usr/", "/rw_data/", "/var/", "/home/", "/opt/")


def err(errors: list[str], message: str) -> None:
    errors.append(message)


def valid_path(path: str) -> bool:
    return bool(path) and path.startswith("/") and "/../" not in path and \
        not path.endswith("/..") and "/./" not in path and "//" not in path


def validate(manifest: dict) -> list[str]:
    errors: list[str] = []
    if not isinstance(manifest, dict):
        return ["manifest must be an object"]
    if manifest.get("schema") != 2:
        err(errors, "schema must be 2")
    pkg_id = manifest.get("id")
    if not isinstance(pkg_id, str) or not ID_RE.match(pkg_id):
        err(errors, "invalid package id")
    if not isinstance(manifest.get("version"), str) or not manifest["version"].strip():
        err(errors, "empty package version")
    lineage = manifest.get("lineage")
    if not isinstance(lineage, str) or not LINEAGE_RE.match(lineage):
        err(errors, "invalid lineage")
    cls = manifest.get("class")
    if cls not in CLASSES:
        err(errors, f"unknown class: {cls}")
    scope = manifest.get("scope")
    if scope not in SCOPES:
        err(errors, f"unknown scope: {scope}")
    if cls == "app" and scope not in SCOPES:
        err(errors, "app scope must be package or system")
    if cls in {"mod", "platform"} and scope != "system":
        err(errors, f"class {cls} requires scope system")
    if cls in {"runtime", "task"} and scope != "package":
        err(errors, f"class {cls} requires scope package")
    if manifest.get("protected") and manifest.get("removable"):
        err(errors, "protected package cannot be removable")
    if not isinstance(manifest.get("firmware"), list) or not manifest["firmware"]:
        err(errors, "no firmware")
    if not isinstance(manifest.get("arch"), list) or not manifest["arch"]:
        err(errors, "no arch")

    payload = manifest.get("payload")
    payload_by_path: dict[str, dict] = {}
    if not isinstance(payload, list) or not payload:
        err(errors, "payload must be a non-empty list")
    else:
        for entry in payload:
            if not isinstance(entry, dict):
                err(errors, "payload entry is not an object")
                continue
            path = entry.get("path")
            if not isinstance(path, str) or not path or path.startswith("/") or \
                    path.startswith("./") or "/../" in path:
                err(errors, f"invalid payload path: {path!r}")
                continue
            if path in payload_by_path:
                err(errors, f"duplicate payload path: {path}")
            digest = entry.get("sha256")
            if not isinstance(digest, str) or not HEX_RE.match(digest.lower()):
                err(errors, f"invalid payload sha256: {path}")
            size = entry.get("size")
            if not isinstance(size, int) or size < 0 or size > 64 * 1024 * 1024:
                err(errors, f"invalid payload size: {path}")
            payload_by_path[path] = entry

    files = manifest.get("files")
    destinations: dict[str, dict] = {}
    if not isinstance(files, list) or not files:
        err(errors, "files must be a non-empty list")
    else:
        for entry in files:
            if not isinstance(entry, dict):
                err(errors, "file entry is not an object")
                continue
            dest = entry.get("destination")
            if not isinstance(dest, str) or not valid_path(dest):
                err(errors, f"invalid destination: {dest!r}")
                continue
            if dest in destinations:
                err(errors, f"duplicate destination: {dest}")
            destinations[dest] = entry
            if any(dest == p for p in PROTECTED):
                err(errors, f"protected system path: {dest}")
            if not dest.startswith(ALLOWED_PREFIXES):
                err(errors, f"destination outside managed prefixes: {dest}")
            member = entry.get("payload")
            if member not in payload_by_path:
                err(errors, f"file references unknown payload member: {member}")
                continue
            digest = entry.get("sha256")
            if not isinstance(digest, str) or not HEX_RE.match(digest.lower()):
                err(errors, f"invalid file sha256: {dest}")
            elif digest.lower() != payload_by_path[member]["sha256"].lower():
                err(errors, f"file sha256 does not match payload: {dest}")
            if entry.get("size") != payload_by_path[member]["size"]:
                err(errors, f"file size does not match payload: {dest}")
            mode = entry.get("mode", 0o644)
            if not isinstance(mode, int) or mode & ~0o7777:
                err(errors, f"invalid mode: {dest}")
            prior = entry.get("prior")
            validate_prior(errors, dest, prior)

    services = manifest.get("services", [])
    if not isinstance(services, list):
        err(errors, "services must be a list")
    else:
        seen_units = set()
        for service in services:
            if not isinstance(service, dict):
                err(errors, "service entry is not an object")
                continue
            unit = service.get("unit")
            if not isinstance(unit, str) or not unit.endswith(".service") or \
                    "/" in unit or any(c.isspace() for c in unit):
                err(errors, f"invalid service unit: {unit!r}")
                continue
            if unit in seen_units:
                err(errors, f"duplicate service: {unit}")
            seen_units.add(unit)
            if not any(d.endswith("/" + unit) for d in destinations):
                err(errors, f"service unit is not installed by files: {unit}")
            if not isinstance(service.get("enable"), bool):
                err(errors, f"service enable must be boolean: {unit}")
            if "enabled" in service or "active" in service or "require_active" in service:
                err(errors, f"service uses a legacy activation key: {unit}")
            if "start" in service and service["start"] not in ("try", "require"):
                err(errors, f"service start must be try/require: {unit}")
            if "runtime_control" in service and not isinstance(service["runtime_control"], bool):
                err(errors, f"service runtime_control must be boolean: {unit}")

    data = manifest.get("data", [])
    if not isinstance(data, list):
        err(errors, "data must be a list")
    else:
        seen_data = set()
        for entry in data:
            path = entry.get("path") if isinstance(entry, dict) else None
            if not isinstance(path, str) or not valid_path(path) or \
                    not (path.startswith("/rw_data/") or path.startswith("/home/")):
                err(errors, f"invalid data path: {path!r}")
                continue
            if path in seen_data:
                err(errors, f"duplicate data path: {path}")
            seen_data.add(path)

    adopt = manifest.get("adopt")
    if adopt is not None:
        if not isinstance(adopt, dict) or set(adopt) != {"legacy_id", "inventory_path"}:
            err(errors, "adopt must be {legacy_id, inventory_path}")
        else:
            if not isinstance(adopt["legacy_id"], str) or not ID_RE.match(adopt["legacy_id"]):
                err(errors, "invalid adopt legacy_id")
            if adopt["legacy_id"] == pkg_id:
                err(errors, "adopt legacy_id must differ from id")
            if not isinstance(adopt["inventory_path"], str) or \
                    not valid_path(adopt["inventory_path"]):
                err(errors, "invalid adopt inventory_path")

    ui = manifest.get("ui", {})
    if not isinstance(ui, dict):
        err(errors, "ui must be an object")
    else:
        tiles = ui.get("tiles", [])
        if not isinstance(tiles, list):
            err(errors, "ui.tiles must be a list")
        else:
            tile_ids = set()
            for tile in tiles:
                tile_id = tile.get("tile_id") if isinstance(tile, dict) else None
                if not isinstance(tile_id, str) or not ID_RE.match(tile_id):
                    err(errors, f"invalid tile id: {tile_id!r}")
                    continue
                if tile_id in tile_ids:
                    err(errors, f"duplicate tile id: {tile_id}")
                tile_ids.add(tile_id)
                if not isinstance(tile.get("display_name"), str) or \
                        not tile["display_name"].strip():
                    err(errors, f"empty tile display_name: {tile_id}")
                for key in ("tile_qml", "page_qml", "icon"):
                    path = tile.get(key)
                    if path not in destinations:
                        err(errors, f"tile {tile_id} {key} is not a package destination")

    relations = manifest.get("relations", {})
    if not isinstance(relations, dict):
        err(errors, "relations must be an object")
    else:
        provides = set()
        for cap in relations.get("provides", []):
            if not isinstance(cap, dict) or not CAP_RE.match(str(cap.get("name"))) or \
                    not isinstance(cap.get("version"), int) or cap["version"] < 1:
                err(errors, "invalid provides capability")
                continue
            provides.add((cap["name"], cap["version"]))
        requires = set()
        for cap in relations.get("requires", []):
            if not isinstance(cap, dict) or not CAP_RE.match(str(cap.get("name"))) or \
                    not isinstance(cap.get("version"), int) or cap["version"] < 1:
                err(errors, "invalid requires capability")
                continue
            requires.add((cap["name"], cap["version"]))
        conflicts = set()
        for cap in relations.get("conflicts", []):
            if not isinstance(cap, dict) or not CAP_RE.match(str(cap.get("name"))) or \
                    not isinstance(cap.get("version"), int) or cap["version"] < 1:
                err(errors, "invalid conflict capability")
                continue
            if cap.get("severity") not in {"hard", "soft"}:
                err(errors, "conflict severity must be hard or soft")
            key = (cap["name"], cap["version"])
            if key in conflicts:
                err(errors, "duplicate conflict capability")
            if key in provides or key in requires:
                err(errors, "package conflicts with a capability it provides/requires")
            conflicts.add(key)
        replaces = relations.get("replaces", [])
        if not isinstance(replaces, list):
            err(errors, "replaces must be a list")
        else:
            seen = set()
            for legacy in replaces:
                if not isinstance(legacy, str) or not ID_RE.match(legacy):
                    err(errors, f"invalid replaced package id: {legacy!r}")
                elif legacy == pkg_id:
                    err(errors, "package cannot replace itself")
                elif legacy in seen:
                    err(errors, f"duplicate replaced package id: {legacy}")
                else:
                    seen.add(legacy)

    changes = manifest.get("system_changes", [])
    if not isinstance(changes, list):
        err(errors, "system_changes must be a list")
    else:
        for change in changes:
            kind = change.get("kind") if isinstance(change, dict) else None
            if kind not in CHANGE_KINDS:
                err(errors, f"unknown system change: {kind!r}")
            elif kind == "wifi-namespace-migrate" and change.get("version", 1) != 1:
                err(errors, "unsupported wifi-namespace-migrate version")
            elif kind == "preserve-and-replace":
                source = change.get("source")
                digest = change.get("sha256")
                if source not in destinations:
                    err(errors, f"preserve-and-replace source is not package-owned: {source}")
                elif not isinstance(digest, str) or not HEX_RE.match(digest.lower()):
                    err(errors, f"preserve-and-replace has invalid sha256: {source}")
                if not isinstance(change.get("destination"), str) or \
                        not valid_path(change["destination"]):
                    err(errors, "preserve-and-replace has invalid destination")

    permissions = manifest.get("permissions", {})
    if not isinstance(permissions, dict) or not isinstance(permissions.get("micom", []), list):
        err(errors, "permissions.micom must be a list")

    validation = manifest.get("validation", {})
    if not isinstance(validation, dict):
        err(errors, "validation must be an object")
    else:
        if validation.get("level") not in {
                "unvalidated", "offline-validated", "vm-validated",
                "car-validated", "wip"}:
            err(errors, "invalid validation level")
        names = set()
        for facet in validation.get("facets", []):
            if not isinstance(facet, dict) or not isinstance(facet.get("name"), str):
                err(errors, "invalid validation facet")
                continue
            if not ID_RE.match(facet["name"]):
                err(errors, f"invalid validation facet name: {facet['name']}")
            if facet["name"] in names:
                err(errors, f"duplicate validation facet: {facet['name']}")
            names.add(facet["name"])

    if not manifest.get("operations", []) == []:
        err(errors, "operations are not used by this package")
    return errors


def validate_prior(errors: list[str], dest: str, prior: object) -> None:
    if prior is None:
        err(errors, f"missing prior: {dest}")
        return
    if not isinstance(prior, dict):
        err(errors, f"prior is not an object: {dest}")
        return
    kind = prior.get("kind")
    if kind == "absent":
        if set(prior) != {"kind"}:
            err(errors, f"prior absent has extra keys: {dest}")
    elif kind == "sha256":
        if set(prior) != {"kind", "value"} or not HEX_RE.match(str(prior.get("value")).lower()):
            err(errors, f"invalid prior sha256: {dest}")
    elif kind == "installed":
        if set(prior) != {"kind"}:
            err(errors, f"prior installed has extra keys: {dest}")
    elif kind == "any_of":
        values = prior.get("values")
        if set(prior) != {"kind", "values"} or not isinstance(values, list) or not values:
            err(errors, f"invalid prior any_of: {dest}")
            return
        seen = set()
        for value in values:
            if not isinstance(value, str) or not HEX_RE.match(value.lower()):
                err(errors, f"invalid any_of hash: {dest}")
            elif value in seen:
                err(errors, f"duplicate any_of hash: {dest}")
            seen.add(value)
    else:
        err(errors, f"unknown prior kind: {dest}")


def main() -> int:
    if len(sys.argv) != 2:
        raise SystemExit("usage: validate_manifest.py <manifest.json>")
    manifest = json.loads(Path(sys.argv[1]).read_text(encoding="utf-8"))
    errors = validate(manifest)
    if errors:
        for error in errors:
            print(f"FAIL: {error}", file=sys.stderr)
        return 1
    print("PASS: schema-2 manifest shape")
    return 0


if __name__ == "__main__":
    sys.exit(main())
