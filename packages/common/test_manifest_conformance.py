#!/usr/bin/env python3
# SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
# SPDX-License-Identifier: AGPL-3.0-only
"""Machine-check the TS6 package artifacts against the manager rules.

This is a hermetic conformance test: it parses the shipped schema-2
manifests, the source ``ui/contributions.json`` descriptors, the adapter QML
and the manager's published QML generation. It does not need the manager
binary, a Cargo toolchain, or a built payload.

It mirrors the rules that are otherwise split across
``scourge-core/src/manifest.rs`` (schema/class/scope, identity, destination,
tile and contribution shape) and
``scourge-core/src/transaction.rs::check_schema2_scope_and_ownership``
(package-owned destinations, own unit, tiles). A mutation fixture at the end
proves the checks are not no-ops.

Unknown top-level manifest keys are rejected here because the manager derives
``Manifest`` with ``deny_unknown_fields``; ``services[].start`` is optional,
matching the manager's "install without starting" default. One check is
deliberately stricter than the manager and is a TS6 policy gate, not a mirror:
``arch`` must be exactly ``["x86_64"]`` (the manager only rejects an empty
list; the car is x86_64-only).

Run directly:

    python3 packages/common/test_manifest_conformance.py
"""
from __future__ import annotations

import copy
import hashlib
import json
import re
import sys
from pathlib import Path, PurePosixPath

ROOT = Path(__file__).resolve().parents[2]
DOCS = ROOT / "docs" / "25-package-platform.md"
LAYOUT_RS = ROOT / "packages/manager/crates/scourge-core/src/layout.rs"

# The TS6 packages, all seven tweaks-debloat-* plugin packages and
# tweaks-dlt. `sigfree` is deliberately absent.
PACKAGES = {
    "tweaks-core": "tweaks-core",
    "tweaks": "tweaks-host",
    "tweaks-night-mode": "tweaks-night-mode",
    "tweaks-deep-red": "tweaks-deep-red",
    "tweaks-disclaimer": "tweaks-disclaimer",
    "tweaks-auto-dst": "tweaks-auto-dst",
    "tweaks-ota-block": "tweaks-ota-block",
    "tweaks-dlt": "tweaks-dlt",
    "reboot": "reboot",
    "tweaks-debloat-preload": "tweaks-debloat-preload",
    "tweaks-debloat-dlt-throttle": "tweaks-debloat-dlt-throttle",
    "tweaks-debloat-home-qml": "tweaks-debloat-home-qml",
    "tweaks-debloat-plugin-trim": "tweaks-debloat-plugin-trim",
    "tweaks-debloat-smack-cache": "tweaks-debloat-smack-cache",
    "tweaks-debloat-ui-gate": "tweaks-debloat-ui-gate",
    "tweaks-debloat-systemd-tune": "tweaks-debloat-systemd-tune",
}

CLASSES = {"app", "mod", "runtime", "task", "platform"}
SCOPES = {"package", "system"}
CLASS_SCOPES = {
    "app": {"package", "system"},
    "mod": {"system"},
    "runtime": {"package"},
    "task": {"package"},
    "platform": {"system"},
}
PRIOR_KINDS = {"absent", "sha256", "installed", "any_of"}
CONTROL_KINDS = {"toggle", "slider", "select", "timezone", "action"}
SYSTEM_CHANGES = {
    "account-ensure",
    "account-rename",
    "data-move",
    "unit-replace",
    "vendor-copy",
    "preserve-and-replace",
    "qml-replace",
    "file-retire",
    "home-ui-refresh",
    "wifi-namespace-migrate",
}
CONTROL_KEYS = {
    "id", "kind", "title", "order", "description", "group",
    "allow_driving", "default", "min", "max", "step", "base", "unit",
    "options", "options_file", "options_sha256", "confirm", "danger",
    "apply",
}
PAGE_KEYS = {
    "id", "type", "title", "order", "path", "sha256", "generation",
    "imports",
}
DESCRIPTOR_KEYS = {
    "contract", "schema", "host", "host_abi", "package", "type",
    "description", "controls", "contributions",
}
# `Manifest` in scourge-core/src/manifest.rs, which denies unknown fields.
MANIFEST_KEYS = {
    "schema", "id", "version", "class", "display_name", "description",
    "firmware", "arch", "manager_min", "protected", "removable",
    "requires_reboot", "default_install", "payload", "files", "operations",
    "services", "permissions", "data", "lineage", "scope", "ui", "relations",
    "system_changes", "adopt", "validation",
}
ID_RE = re.compile(r"^[a-z0-9][a-z0-9.-]{0,63}$")
NAME_RE = re.compile(r"^[a-z0-9][a-z0-9._-]{0,127}$")
VERSION_RE = re.compile(r"^[0-9]+\.[0-9]+\.[0-9]+$")
LOWER_SHA_RE = re.compile(r"^[0-9a-f]{64}$")
HEX_SHA_RE = re.compile(r"^[0-9a-fA-F]{64}$")
QML_GENERATION_RE = re.compile(
    r"property\s+int\s+qmlGeneration\s*:\s*([0-9]+)")
MANAGER_GENERATION_RE = re.compile(r'"qml_generation"\s*:\s*([0-9]+)')


def load_json(path: Path) -> object:
    return json.loads(path.read_text(encoding="utf-8"))


def valid_id(value: object) -> bool:
    return isinstance(value, str) and bool(ID_RE.fullmatch(value))


def valid_name(value: object) -> bool:
    return isinstance(value, str) and bool(NAME_RE.fullmatch(value))


def valid_lineage(value: object) -> bool:
    return (isinstance(value, str) and bool(NAME_RE.fullmatch(value))
            and not any(not part for part in value.split(".")))


def valid_sha(value: object, *, lower: bool = False) -> bool:
    if not isinstance(value, str):
        return False
    return bool((LOWER_SHA_RE if lower else HEX_SHA_RE).fullmatch(value))


def under_prefix(path: str, prefix: str) -> bool:
    return path == prefix.rstrip("/") or path.startswith(prefix)


def package_dir(package: str) -> Path:
    return ROOT / "packages" / PACKAGES[package]


def issues(problems: list[str], condition: bool, message: str) -> None:
    if not condition:
        problems.append(message)


def owned_prefixes(package: str) -> list[str]:
    return [
        f"/app/share/scourge/packages/{package}/",
        f"/app/share/AppHomeScreen/qml_eco3.0/component/scourge-packages/{package}/",
        f"/app/share/AppHomeScreen/qml_eco3.0/HomeScreen/scourge-packages/{package}/",
        f"/rw_data/{package}/",
        f"/rw_data/scourge/packages/{package}/",
    ]


def is_package_owned(package: str, destination: str,
                     units: list[str]) -> bool:
    if any(under_prefix(destination, p) for p in owned_prefixes(package)):
        return True
    return destination in {f"/etc/systemd/system/{u}" for u in units}


def validate_destination(problems: list[str], package: str, label: str,
                         destination: object) -> None:
    if not isinstance(destination, str) or not destination.startswith("/"):
        problems.append(f"{label}: destination must be absolute: {destination!r}")
        return
    path = PurePosixPath(destination)
    if str(path) != destination or "//" in destination:
        problems.append(f"{label}: destination is not normalized: {destination}")
    if any(part in (".", "..") for part in path.parts):
        problems.append(f"{label}: destination contains . or ..: {destination}")
    if destination.endswith("/"):
        problems.append(f"{label}: destination is a directory: {destination}")


def artifact_source(package: str, destination: str) -> Path | None:
    """Resolve an installed AppHomeScreen destination to its source file.

    The two shipped QML packages keep their sources under
    ``packages/<dir>/artifacts/qml/AppHomeScreen/...``. QML payloads are
    checked after this resolution; binaries and icons are not.
    """
    if not destination.startswith("/app/share/"):
        return None
    relative = destination[len("/app/share/"):]
    base = package_dir(package) / "artifacts"
    for candidate in (base / relative, base / "qml" / relative):
        if candidate.is_file():
            return candidate
    return None


def manager_qml_generation(problems: list[str]) -> int:
    text = LAYOUT_RS.read_text(encoding="utf-8")
    values = {int(value) for value in MANAGER_GENERATION_RE.findall(text)}
    if not values and '"qml_generation": tile.qml_generation' in text:
        # The manager now serializes the per-tile value; its default
        # generation is declared in the Rust struct literal.
        values = {int(value) for value in
                  re.findall(r"qml_generation:\s*([0-9]+)\s*,", text)}
    if len(values) != 1:
        problems.append(
            "manager layout.rs must publish exactly one qml_generation; "
            f"found {sorted(values)}")
        return -1
    return values.pop()


def validate_manifest(package: str, document: object,
                      manager_generation: int) -> list[str]:
    problems: list[str] = []
    if not isinstance(document, dict):
        return [f"{package}: manifest is not a JSON object"]

    unknown = set(document) - MANIFEST_KEYS
    if unknown:
        problems.append(f"{package}: unknown manifest keys {sorted(unknown)}")

    issues(problems, document.get("schema") == 2,
           f"{package}: schema must be 2")
    issues(problems, document.get("id") == package,
           f"{package}: id is {document.get('id')!r}")
    issues(problems, valid_id(document.get("id")),
           f"{package}: invalid id {document.get('id')!r}")
    issues(problems, isinstance(document.get("version"), str)
           and bool(VERSION_RE.fullmatch(document["version"])),
           f"{package}: version is not x.y.z")
    issues(problems, valid_lineage(document.get("lineage")),
           f"{package}: invalid lineage {document.get('lineage')!r}")
    for field in ("display_name", "description"):
        value = document.get(field)
        issues(problems, isinstance(value, str) and bool(value.strip()),
               f"{package}: {field} must be non-empty")
    manager_min = document.get("manager_min")
    issues(problems, isinstance(manager_min, str)
           and bool(VERSION_RE.fullmatch(manager_min)),
           f"{package}: manager_min is not x.y.z")

    package_class = document.get("class")
    scope = document.get("scope")
    issues(problems, package_class in CLASSES,
           f"{package}: unknown class {package_class!r}")
    issues(problems, scope in SCOPES,
           f"{package}: unknown scope {scope!r}")
    if package_class in CLASS_SCOPES and scope in SCOPES:
        issues(problems, scope in CLASS_SCOPES[package_class],
               f"{package}: class {package_class} cannot use scope {scope}")

    protected = document.get("protected")
    removable = document.get("removable")
    issues(problems, isinstance(protected, bool)
           and isinstance(removable, bool),
           f"{package}: protected/removable must be booleans")
    issues(problems, not (protected is True and removable is True),
           f"{package}: a protected package cannot be removable")

    firmware = document.get("firmware")
    issues(problems, isinstance(firmware, list) and firmware
           and all(isinstance(item, str) and item for item in firmware),
           f"{package}: firmware must be a non-empty string list")
    arch = document.get("arch")
    issues(problems, isinstance(arch, list) and arch == ["x86_64"],
           f"{package}: arch must be exactly ['x86_64'] (TS6 policy gate)")

    payload = document.get("payload")
    issues(problems, isinstance(payload, list),
           f"{package}: payload must be a list")
    payload_by_path: dict[str, dict] = {}
    if isinstance(payload, list):
        for index, entry in enumerate(payload):
            label = f"{package}: payload[{index}]"
            if not isinstance(entry, dict):
                problems.append(f"{label}: not an object")
                continue
            path = entry.get("path")
            if not isinstance(path, str) or not path or path.startswith("/"):
                problems.append(f"{label}: invalid path {path!r}")
                continue
            if any(part in (".", "..") for part in PurePosixPath(path).parts):
                problems.append(f"{label}: path contains . or ..: {path}")
            if path in payload_by_path:
                problems.append(f"{label}: duplicate payload path {path}")
            payload_by_path[path] = entry
            issues(problems, valid_sha(entry.get("sha256")),
                   f"{label}: invalid sha256")
            issues(problems, isinstance(entry.get("size"), int)
                   and entry["size"] >= 0,
                   f"{label}: invalid size")

    files = document.get("files")
    issues(problems, isinstance(files, list), f"{package}: files must be a list")
    file_by_destination: dict[str, dict] = {}
    services = document.get("services")
    units: list[str] = []
    if isinstance(services, list):
        for service in services:
            if isinstance(service, dict) and isinstance(service.get("unit"), str):
                units.append(service["unit"])

    if isinstance(files, list):
        for index, entry in enumerate(files):
            label = f"{package}: files[{index}]"
            if not isinstance(entry, dict):
                problems.append(f"{label}: not an object")
                continue
            destination = entry.get("destination")
            validate_destination(problems, package, label, destination)
            if not isinstance(destination, str):
                continue
            if destination in file_by_destination:
                problems.append(f"{label}: duplicate destination {destination}")
            file_by_destination[destination] = entry
            issues(problems, is_package_owned(package, destination, units),
                   f"{label}: destination is not package-owned: {destination}")
            source = entry.get("payload")
            issues(problems, isinstance(source, str)
                   and source in payload_by_path,
                   f"{label}: references unknown payload {source!r}")
            if isinstance(source, str) and source in payload_by_path:
                issues(problems,
                       entry.get("sha256") == payload_by_path[source].get("sha256")
                       and entry.get("size") == payload_by_path[source].get("size"),
                       f"{label}: sha256/size do not match payload {source}")
            issues(problems, valid_sha(entry.get("sha256")),
                   f"{label}: invalid sha256")
            mode = entry.get("mode")
            issues(problems, isinstance(mode, int) and 0 <= mode <= 0o7777,
                   f"{label}: invalid mode {mode!r}")
            prior = entry.get("prior")
            if not isinstance(prior, dict) or prior.get("kind") not in PRIOR_KINDS:
                problems.append(f"{label}: invalid prior {prior!r}")
            elif prior["kind"] == "sha256":
                issues(problems, valid_sha(prior.get("value"), lower=True),
                       f"{label}: prior sha256 is invalid")
            elif prior["kind"] == "any_of":
                values = prior.get("values")
                issues(problems, isinstance(values, list) and values
                       and all(valid_sha(v, lower=True) for v in values)
                       and len(set(values)) == len(values),
                       f"{label}: prior any_of is invalid")

    data = document.get("data")
    if isinstance(data, list):
        seen_data: set[str] = set()
        for entry in data:
            if not isinstance(entry, dict):
                problems.append(f"{package}: data entry is not an object")
                continue
            path = entry.get("path")
            if isinstance(path, str):
                if path in seen_data:
                    problems.append(f"{package}: duplicate data path {path}")
                seen_data.add(path)
                issues(problems,
                       under_prefix(path, f"/rw_data/{package}/")
                       or under_prefix(path, f"/rw_data/scourge/packages/{package}/"),
                       f"{package}: data path is not package-owned: {path}")
            else:
                problems.append(f"{package}: data path is not a string")

    if isinstance(services, list):
        seen_units: set[str] = set()
        for service in services:
            if not isinstance(service, dict):
                problems.append(f"{package}: service entry is not an object")
                continue
            unit = service.get("unit")
            if not isinstance(unit, str) or not unit.endswith(".service") \
                    or "/" in unit or any(c.isspace() for c in unit):
                problems.append(f"{package}: invalid service unit {unit!r}")
                continue
            if unit in seen_units:
                problems.append(f"{package}: duplicate service unit {unit}")
            seen_units.add(unit)
            unit_path = f"/etc/systemd/system/{unit}"
            issues(problems, unit_path in file_by_destination,
                   f"{package}: service {unit} is not installed by files[]")
            issues(problems, service.get("start") in (None, "try", "require"),
                   f"{package}: service {unit} has invalid start")

    relations = document.get("relations")
    if relations is not None:
        if not isinstance(relations, dict):
            problems.append(f"{package}: relations must be an object")
        else:
            for capability in relations.get("provides", []):
                if not isinstance(capability, dict):
                    problems.append(f"{package}: provides entry is not an object")
                    continue
                issues(problems, valid_name(capability.get("name")),
                       f"{package}: invalid provided capability name")
                issues(problems, capability.get("range") is None,
                       f"{package}: provided capability may not carry a range")
            for capability in relations.get("requires", []):
                if not isinstance(capability, dict):
                    problems.append(f"{package}: requires entry is not an object")
                else:
                    issues(problems, valid_name(capability.get("name")),
                           f"{package}: invalid required capability name")
            for conflict in relations.get("conflicts", []):
                if not isinstance(conflict, dict):
                    problems.append(f"{package}: conflict entry is not an object")
                    continue
                issues(problems, conflict.get("kind") in ("capability", "package"),
                       f"{package}: invalid conflict kind")
                issues(problems, conflict.get("severity") in ("hard", "soft"),
                       f"{package}: invalid conflict severity")
            for replace in relations.get("replaces", []):
                value = replace.get("id") if isinstance(replace, dict) else replace
                issues(problems, valid_id(value),
                       f"{package}: invalid replaces target {value!r}")

    changes = document.get("system_changes", [])
    if isinstance(changes, list):
        for change in changes:
            kind = change.get("kind") if isinstance(change, dict) else None
            issues(problems, kind in SYSTEM_CHANGES,
                   f"{package}: unknown system change {kind!r}")
    else:
        problems.append(f"{package}: system_changes must be a list")

    adopt = document.get("adopt", [])
    issues(problems, isinstance(adopt, list) and len(adopt) <= 1,
           f"{package}: adopt must be zero or one descriptor")

    ui = document.get("ui")
    if ui is None:
        ui = {}
    if not isinstance(ui, dict):
        problems.append(f"{package}: ui must be an object")
        ui = {}
    tiles = ui.get("tiles", [])
    contributions = ui.get("contributions", [])
    issues(problems, isinstance(tiles, list), f"{package}: ui.tiles must be a list")
    issues(problems, isinstance(contributions, list),
           f"{package}: ui.contributions must be a list")
    if isinstance(tiles, list):
        if package_class in ("mod", "runtime", "task") and tiles:
            problems.append(f"{package}: class {package_class} cannot declare tiles")
        seen_tiles: set[str] = set()
        for index, tile in enumerate(tiles):
            label = f"{package}: ui.tiles[{index}]"
            if not isinstance(tile, dict):
                problems.append(f"{label}: not an object")
                continue
            tile_id = tile.get("tile_id")
            if not valid_id(tile_id):
                problems.append(f"{label}: invalid tile_id {tile_id!r}")
                continue
            if tile_id in seen_tiles:
                problems.append(f"{label}: duplicate tile_id {tile_id}")
            seen_tiles.add(tile_id)
            issues(problems, isinstance(tile.get("display_name"), str)
                   and bool(tile["display_name"].strip()),
                   f"{label}: display_name must be non-empty")
            issues(problems, isinstance(tile.get("order"), int)
                   and 0 <= tile["order"] <= 10_000,
                   f"{label}: order is outside 0..10000")
            issues(problems, isinstance(tile.get("allow_driving"), bool),
                   f"{label}: allow_driving must be a boolean")
            for kind in ("tile_qml", "page_qml", "icon"):
                path = tile.get(kind)
                if not isinstance(path, str) or not path:
                    problems.append(f"{label}: {kind} must be non-empty")
                    continue
                if path.startswith("/"):
                    issues(problems, is_package_owned(package, path, units),
                           f"{label}: {kind} is outside the package namespaces: {path}")
                    issues(problems, path in file_by_destination,
                           f"{label}: {kind} is not an installed destination: {path}")
                else:
                    prefix = f"scourge-packages/{package}/"
                    issues(problems, path.startswith(prefix),
                           f"{label}: {kind} must be under {prefix}: {path}")
                    suffix = "/component/" if kind != "page_qml" else "/HomeScreen/"
                    issues(problems, any(dest.endswith(suffix + path)
                                         for dest in file_by_destination),
                           f"{label}: {kind} does not match an installed destination: {path}")

    if isinstance(contributions, list):
        seen_controls: set[tuple[str, str]] = set()
        for descriptor in contributions:
            problems.extend(validate_descriptor(package, descriptor,
                                                file_by_destination,
                                                payload_by_path))
            if isinstance(descriptor, dict) and isinstance(descriptor.get("host"), str):
                entries = []
                for key in ("controls", "contributions"):
                    value = descriptor.get(key)
                    if isinstance(value, list):
                        entries.extend(value)
                for entry in entries:
                    if isinstance(entry, dict) and isinstance(entry.get("id"), str):
                        key = (descriptor["host"], entry["id"])
                        if key in seen_controls:
                            problems.append(
                                f"{package}: duplicate control {key}")
                        seen_controls.add(key)

    if isinstance(tiles, list):
        problems.extend(validate_qml(package, tiles, file_by_destination,
                                     manager_generation))
    return problems


def validate_descriptor(package: str, descriptor: object,
                        file_by_destination: dict[str, dict],
                        payload_by_path: dict[str, dict]) -> list[str]:
    problems: list[str] = []
    label = f"{package}: ui.contributions"
    if not isinstance(descriptor, dict):
        return [f"{label}: descriptor is not an object"]
    unknown = set(descriptor) - DESCRIPTOR_KEYS
    if unknown:
        problems.append(f"{label}: unknown keys {sorted(unknown)}")
    issues(problems, descriptor.get("contract") == "ui.contributions@1",
           f"{label}: contract must be ui.contributions@1")
    issues(problems, descriptor.get("schema") == 1,
           f"{label}: schema must be 1")
    issues(problems, descriptor.get("package") == package,
           f"{label}: package must be {package}")
    combo = (descriptor.get("host"), descriptor.get("host_abi"),
             descriptor.get("type"))
    issues(problems, combo in {
        ("tweaks", "ui.host.tweaks@1", "control"),
        ("network", "ui.host.network@1", "page"),
    }, f"{label}: unsupported host/abi/type {combo!r}")

    if combo == ("tweaks", "ui.host.tweaks@1", "control"):
        controls = descriptor.get("controls")
        issues(problems, isinstance(controls, list) and bool(controls),
               f"{label}: control descriptor needs controls")
        issues(problems, not descriptor.get("contributions"),
               f"{label}: control descriptor may not carry pages")
        if isinstance(controls, list):
            for control in controls:
                problems.extend(validate_control(package, control,
                                                 file_by_destination))
    elif combo == ("network", "ui.host.network@1", "page"):
        pages = descriptor.get("contributions")
        issues(problems, isinstance(pages, list) and bool(pages),
               f"{label}: page descriptor needs pages")
        issues(problems, not descriptor.get("controls"),
               f"{label}: page descriptor may not carry controls")
        if isinstance(pages, list):
            for page in pages:
                problems.extend(validate_page(package, page))
    return problems


def validate_control(package: str, control: object,
                     file_by_destination: dict[str, dict]) -> list[str]:
    problems: list[str] = []
    label = f"{package}: control"
    if not isinstance(control, dict):
        return [f"{label}: not an object"]
    unknown = set(control) - CONTROL_KEYS
    if unknown:
        problems.append(f"{label}: unknown keys {sorted(unknown)}")
    control_id = control.get("id")
    if not isinstance(control_id, str) or not ID_RE.fullmatch(control_id) \
            or ".." in control_id:
        problems.append(f"{label}: invalid id {control_id!r}")
        control_id = str(control_id)
    label = f"{package}: control {control_id}"
    kind = control.get("kind")
    issues(problems, kind in CONTROL_KINDS, f"{label}: invalid kind {kind!r}")
    issues(problems, isinstance(control.get("title"), str)
           and 0 < len(control["title"]) <= 120,
           f"{label}: title must be 1..120 characters")
    issues(problems, isinstance(control.get("order"), int)
           and 0 <= control["order"] <= 10_000,
           f"{label}: order is outside 0..10000")
    issues(problems, isinstance(control.get("description", ""), str)
           and len(control.get("description", "")) <= 500,
           f"{label}: description is too long")
    issues(problems, isinstance(control.get("group", ""), str)
           and len(control.get("group", "")) <= 80,
           f"{label}: group is too long")
    issues(problems, isinstance(control.get("allow_driving", False), bool),
           f"{label}: allow_driving must be a boolean")
    apply = control.get("apply")
    if not isinstance(apply, dict) or set(apply) != {"kind", "service"}:
        problems.append(f"{label}: apply must have exactly kind and service")
    else:
        issues(problems, apply.get("kind") == "http",
               f"{label}: apply.kind must be http")
        issues(problems, valid_id(apply.get("service")),
               f"{label}: apply.service is invalid")

    numeric = any(key in control for key in ("min", "max", "step", "base", "unit"))
    default = control.get("default")
    if kind == "toggle":
        issues(problems, isinstance(default, bool),
               f"{label}: toggle needs a boolean default")
        issues(problems, not numeric and "options" not in control
               and "confirm" not in control,
               f"{label}: toggle carries another value shape")
    elif kind == "slider":
        values = [control.get(key) for key in ("min", "max", "step", "base")]
        issues(problems, all(isinstance(v, int) for v in values),
               f"{label}: slider needs integer min/max/step/base")
        issues(problems, isinstance(default, int),
               f"{label}: slider needs an integer default")
        issues(problems, isinstance(control.get("unit"), str)
               and 0 < len(control["unit"]) <= 16,
               f"{label}: slider needs a unit")
        if all(isinstance(v, int) for v in values) and isinstance(default, int):
            minimum, maximum, step, base = values
            issues(problems, step > 0, f"{label}: step must be positive")
            issues(problems, minimum <= default <= maximum,
                   f"{label}: default is outside min..max")
            if step > 0:
                issues(problems, (default - base) % step == 0,
                       f"{label}: default is not base + n*step")
        issues(problems, "options" not in control and "confirm" not in control,
               f"{label}: slider carries a select/action shape")
    elif kind == "select":
        options = control.get("options")
        ids: set[str] = set()
        if not isinstance(options, list) or not options:
            problems.append(f"{label}: select needs options")
        else:
            for option in options:
                if not isinstance(option, dict) or set(option) != {"id", "label"}:
                    problems.append(f"{label}: option must have id and label")
                    continue
                if not valid_name(option.get("id")) \
                        or not isinstance(option.get("label"), str) \
                        or not option["label"].strip():
                    problems.append(f"{label}: invalid option {option!r}")
                ids.add(option.get("id"))
            issues(problems, len(ids) == len(options),
                   f"{label}: duplicate option ids")
        issues(problems, isinstance(default, str) and default in ids,
               f"{label}: default must be one of the options")
        issues(problems, not numeric and "confirm" not in control,
               f"{label}: select carries a numeric/action shape")
    elif kind == "timezone":
        issues(problems, isinstance(default, str),
               f"{label}: timezone needs a string default")
        options_file = control.get("options_file")
        issues(problems, isinstance(options_file, str)
               and not options_file.startswith("/")
               and ".." not in options_file and "%" not in options_file
               and "?" not in options_file and "#" not in options_file
               and options_file.endswith(".json"),
               f"{label}: invalid options_file {options_file!r}")
        options_sha = control.get("options_sha256")
        issues(problems, valid_sha(options_sha, lower=True),
               f"{label}: invalid options_sha256")
        if isinstance(options_file, str) and isinstance(options_sha, str):
            matches = [
                entry for destination, entry in file_by_destination.items()
                if destination.endswith("/" + options_file)
                and entry.get("sha256") == options_sha
            ]
            issues(problems, bool(matches),
                   f"{label}: options_file is not a hash-pinned package file")
        issues(problems, not numeric and "options" not in control
               and "confirm" not in control,
               f"{label}: timezone carries another value shape")
    elif kind == "action":
        confirm = control.get("confirm")
        issues(problems, isinstance(confirm, str)
               and 0 < len(confirm) <= 240,
               f"{label}: action needs an explicit confirm message")
        issues(problems, "default" not in control and not numeric
               and "options" not in control,
               f"{label}: action carries a value shape")
        issues(problems, "options_file" not in control
               and "options_sha256" not in control,
               f"{label}: action carries a timezone shape")
    if kind != "action" and "danger" in control:
        problems.append(f"{label}: only action controls may declare danger")
    issues(problems, not ("danger" in control
                          and not isinstance(control["danger"], bool)),
           f"{label}: danger must be a boolean")
    return problems


def validate_page(package: str, page: object) -> list[str]:
    problems: list[str] = []
    label = f"{package}: page"
    if not isinstance(page, dict):
        return [f"{label}: not an object"]
    unknown = set(page) - PAGE_KEYS
    if unknown:
        problems.append(f"{label}: unknown keys {sorted(unknown)}")
    page_id = page.get("id")
    issues(problems, isinstance(page_id, str) and valid_id(page_id)
           and ".." not in page_id, f"{label}: invalid id {page_id!r}")
    issues(problems, page.get("type") == "page", f"{label}: type must be page")
    issues(problems, isinstance(page.get("title"), str)
           and 0 < len(page["title"]) <= 120,
           f"{label}: title must be 1..120 characters")
    issues(problems, isinstance(page.get("order"), int)
           and 0 <= page["order"] <= 10_000,
           f"{label}: order is outside 0..10000")
    expected_path = f"scourge-packages/{package}/Page.qml"
    issues(problems, page.get("path") == expected_path,
           f"{label}: path must be {expected_path}")
    issues(problems, valid_sha(page.get("sha256"), lower=True),
           f"{label}: invalid sha256")
    generation = page.get("generation")
    issues(problems, isinstance(generation, str)
           and 0 < len(generation) <= 64
           and all(c.isalnum() or c in "._:-" for c in generation),
           f"{label}: invalid generation")
    imports = page.get("imports", [])
    seen: set[str] = set()
    if isinstance(imports, list):
        for entry in imports:
            if not isinstance(entry, dict) or set(entry) != {"path", "sha256"}:
                problems.append(f"{label}: import must have path and sha256")
                continue
            path = entry.get("path")
            if not isinstance(path, str) or not path.startswith(
                    f"scourge-packages/{package}/") \
                    or ".." in path or "%" in path or "?" in path \
                    or "#" in path:
                problems.append(f"{label}: invalid import path {path!r}")
                continue
            if not (path.endswith(".qml") or path.endswith(".js")):
                problems.append(f"{label}: import is not QML/JS: {path}")
            if path == page.get("path"):
                problems.append(f"{label}: page imports itself")
            if path in seen:
                problems.append(f"{label}: duplicate import {path}")
            seen.add(path)
            issues(problems, valid_sha(entry.get("sha256"), lower=True),
                   f"{label}: invalid import sha256")
    else:
        problems.append(f"{label}: imports must be a list")
    return problems


def qml_generation_checks(package: str, name: str, text: str,
                          manager_generation: int) -> list[str]:
    problems: list[str] = []
    match = QML_GENERATION_RE.search(text)
    issues(problems, match is not None,
           f"{package}: {name} has no property int qmlGeneration")
    if match is not None:
        issues(problems, int(match.group(1)) == manager_generation,
               f"{package}: {name} declares qmlGeneration "
               f"{match.group(1)}, manager publishes {manager_generation}")
    return problems


def validate_qml(package: str, tiles: list,
                 file_by_destination: dict[str, dict],
                 manager_generation: int) -> list[str]:
    problems: list[str] = []
    for tile in tiles:
        if not isinstance(tile, dict):
            continue
        for kind in ("tile_qml", "page_qml"):
            path = tile.get(kind)
            if not isinstance(path, str) or not path:
                continue
            destination = next(
                (dest for dest in file_by_destination
                 if dest.endswith(("/component/" if kind != "page_qml"
                                  else "/HomeScreen/") + path)),
                None)
            if destination is None:
                continue  # already reported by the tile path check
            entry = file_by_destination[destination]
            source = artifact_source(package, destination)
            if source is None:
                problems.append(
                    f"{package}: no source artifact for {destination}")
                continue
            data = source.read_bytes()
            issues(problems,
                   hashlib.sha256(data).hexdigest() == entry.get("sha256")
                   and len(data) == entry.get("size"),
                   f"{package}: manifest hash does not match {source.relative_to(ROOT)}")
            text = data.decode("utf-8", errors="replace")
            problems.extend(qml_generation_checks(
                package, source.name, text, manager_generation))
    return problems


def embedded_descriptor_checks(package: str,
                               document: dict) -> list[str]:
    source = package_dir(package) / "ui" / "contributions.json"
    ui = document.get("ui")
    embedded = ui.get("contributions") if isinstance(ui, dict) else None
    if not source.is_file():
        return [] if not embedded else [
            f"{package}: manifest embeds a descriptor but {source} is missing"]
    problems: list[str] = []
    if not embedded:
        problems.append(f"{package}: {source} exists but the manifest does not embed it")
        return problems
    if embedded != [load_json(source)]:
        problems.append(f"{package}: embedded descriptor differs from {source}")
    return problems


def docs_inventory() -> dict[str, tuple[str, str]]:
    rows: dict[str, tuple[str, str]] = {}
    pattern = re.compile(
        r"^\|\s*`([a-z0-9.-]+)`\s*\|\s*`([a-z]+)`\s*/\s*`([a-z]+)`\s*\|")
    for line in DOCS.read_text(encoding="utf-8").splitlines():
        match = pattern.match(line)
        if match:
            package, package_class, scope = match.groups()
            rows[package] = (package_class, scope)
    return rows


def docs_checks(manifests: dict[str, dict]) -> list[str]:
    problems: list[str] = []
    rows = docs_inventory()
    for package, document in manifests.items():
        if package not in rows:
            problems.append(f"docs/25 package table has no row for {package}")
            continue
        issues(problems,
               rows[package] == (document.get("class"), document.get("scope")),
               f"docs/25 table says {package} is {rows[package][0]}/"
               f"{rows[package][1]}, manifest says "
               f"{document.get('class')}/{document.get('scope')}")
        spec = package_dir(package) / "SPEC.md"
        if not spec.is_file():
            problems.append(f"{package}: SPEC.md is missing")
            continue
        match = re.search(r"class `([a-z]+)`, scope `([a-z]+)`",
                          spec.read_text(encoding="utf-8"))
        if match is None:
            problems.append(f"{package}: SPEC.md does not state class/scope")
        else:
            issues(problems,
                   match.groups() == (document.get("class"), document.get("scope")),
                   f"{package}: SPEC.md says {match.group(1)}/{match.group(2)}, "
                   f"manifest says {document.get('class')}/{document.get('scope')}")
    return problems


def cross_package_checks(manifests: dict[str, dict]) -> list[str]:
    problems: list[str] = []
    owners: dict[tuple[str, str], str] = {}
    service_packages = {
        package for package, document in manifests.items()
        if document.get("services")
    }
    for package, document in manifests.items():
        ui = document.get("ui") or {}
        for descriptor in ui.get("contributions", []):
            if not isinstance(descriptor, dict):
                continue
            host = descriptor.get("host")
            entries = []
            for field in ("controls", "contributions"):
                value = descriptor.get(field)
                if isinstance(value, list):
                    entries.extend(value)
            for entry in entries:
                if not isinstance(entry, dict) or not isinstance(entry.get("id"), str):
                    continue
                key = (host, entry["id"])
                if key in owners and owners[key] != package:
                    problems.append(
                        f"duplicate ui contribution {key}: {owners[key]} and {package}")
                owners[key] = package
            controls = descriptor.get("controls")
            if not isinstance(controls, list):
                continue
            for control in controls:
                if not isinstance(control, dict):
                    continue
                apply = control.get("apply")
                service = apply.get("service") if isinstance(apply, dict) else None
                if service == package:
                    issues(problems, package in service_packages,
                           f"{package}: control applies to itself without a service")
                else:
                    issues(problems, service in service_packages,
                           f"{package}: apply service {service!r} is not a "
                           "service-owning package in this set")
    return problems


def negative_controls(manifests: dict[str, dict],
                      manager_generation: int) -> list[str]:
    """Prove the validator rejects representative mutations.

    Each case names the exact rejection it must produce, so a mutation cannot
    pass by tripping an unrelated check.
    """
    failures: list[str] = []
    cases: list[tuple[str, str, dict, str]] = []

    tweaks_core = copy.deepcopy(manifests["tweaks-core"])
    tweaks_core["scope"] = "system"
    cases.append(("tweaks-core", "runtime/system", tweaks_core,
                  "tweaks-core: class runtime cannot use scope system"))

    protected = copy.deepcopy(manifests["reboot"])
    protected["protected"] = True
    protected["removable"] = True
    cases.append(("reboot", "protected+removable", protected,
                  "reboot: a protected package cannot be removable"))

    unknown = copy.deepcopy(manifests["reboot"])
    unknown["unexpected_field"] = True
    cases.append(("reboot", "unknown manifest key", unknown,
                  "reboot: unknown manifest keys ['unexpected_field']"))

    # The shared HomeScreen file is not package-owned. Pick a destination no
    # tile references, so the only rejection is the ownership one.
    escape = copy.deepcopy(manifests["reboot"])
    shared = "/app/share/AppHomeScreen/qml_eco3.0/component/QHMI_HomeScreenMain_Advanced.qml"
    escape["files"][2]["destination"] = shared
    cases.append(("reboot", "shared HomeScreen destination", escape,
                  f"reboot: files[2]: destination is not package-owned: {shared}"))

    abi = copy.deepcopy(manifests["tweaks-night-mode"])
    abi["ui"]["contributions"][0]["host_abi"] = "ui.host.tweaks@2"
    cases.append(("tweaks-night-mode", "wrong host ABI", abi,
                  "tweaks-night-mode: ui.contributions: unsupported "
                  "host/abi/type"))

    tile = copy.deepcopy(manifests["tweaks"])
    tile["ui"]["tiles"][0]["tile_qml"] = "scourge-packages/other/Tile.qml"
    cases.append(("tweaks", "foreign tile path", tile,
                  "tweaks: ui.tiles[0]: tile_qml must be under "
                  "scourge-packages/tweaks/"))

    slider = copy.deepcopy(manifests["tweaks-disclaimer"])
    slider["ui"]["contributions"][0]["controls"][1]["step"] = 0
    cases.append(("tweaks-disclaimer", "zero slider step", slider,
                  "tweaks-disclaimer: control disclaimer.timeout: "
                  "step must be positive"))

    for package, label, document, expected in cases:
        problems = validate_manifest(package, document, manager_generation)
        if not problems:
            failures.append(f"negative control accepted: {label}")
        elif not any(expected in problem for problem in problems):
            failures.append(
                f"negative control {label} rejected for the wrong reason: "
                f"{problems}")

    # A QML generation mutation must fail even when the manifest is untouched.
    tile_text = (
        "import QtQuick 2.0\nItem {\n"
        "    property int qmlGeneration: 2\n"
        "    signal activated()\n}\n")
    if not qml_generation_checks("reboot", "Tile.qml", tile_text,
                                 manager_generation):
        failures.append("negative control accepted: QML generation mismatch")
    return failures


def main() -> int:
    problems: list[str] = []
    generation = manager_qml_generation(problems)
    manifests: dict[str, dict] = {}
    for package in PACKAGES:
        path = package_dir(package) / "manifest.json"
        if not path.is_file():
            problems.append(f"{package}: missing {path.relative_to(ROOT)}")
            continue
        document = load_json(path)
        manifests[package] = document
        problems.extend(validate_manifest(package, document, generation))
        problems.extend(embedded_descriptor_checks(package, document))
    problems.extend(cross_package_checks(manifests))
    problems.extend(docs_checks(manifests))
    problems.extend(negative_controls(manifests, generation))

    if problems:
        print("\n".join(f"FAIL: {problem}" for problem in problems),
              file=sys.stderr)
        return 1
    print("PASS: thirteen schema-2 manifests, contributions, QML and docs are conformant")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
