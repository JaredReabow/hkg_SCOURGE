#!/usr/bin/env python3
# SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
# SPDX-License-Identifier: AGPL-3.0-only
"""Render and validate the Battery legacy adoption catalog (schema 2).

The catalog is the document `scourge-pkg adopt battery.legacy` reads from
`/rw_data/scourge/legacy_catalog.json` (contract:
`packages/manager/contract/adoption-catalog-v2.schema.json`). Schema 2 matches
one **complete captured file list**: every declared file is checked by exact
sha256/size/mode and files from different sets never combine. There is no
`any_of` and no hash cross-product.

Inputs are tracked evidence only — this tool never reads a car, never opens a
socket and never invents a hash:

* `adopt_inventory.json` — the A1 inventory: absolute target paths, the pin
  source of every component, the explicit set membership, the patched-host
  variants and their restore candidates.
* `legacy_priors.json` — the exact sha256/size pins per component variant.
* `vendor_pins.json` — the owner's own vendor pin (CANService).
* `legacy_assets.json` — the owner asset intake; every pin it records is
  cross-checked against the inventory so the two records cannot drift.

A set is `captured` only when the tracked evidence really is a complete
owner/installer set: it carries the recorded `owner-asset:<sha256>` or
`legacy-installer:<sha256>` provenance pin, at least one pinned file inside the
inventory, no `blocked_by` reason, and a linked intake set that is itself
production-eligible (`owner-provided`/`installer-prior`, `production: true`,
no blockers). Anything else is written `capture_status: capture-pending`, which
`adopt` refuses; a set that claims `captured` while the evidence disagrees is a
hard failure, so pending is never promoted by inference. The `intake_set_id`
link is required for a captured set: without it the intake checks would be
skipped, so a missing link is a failed gate and never an implied pass. A2
members (host QML under /app) are recorded and reported with their reason and
never join the A1 file list, the same split as
`packages/wifi1b/package/scripts/generate_catalog.py`: A1 adoption never
touches /app, so an A2 row neither joins a set nor blocks it.

A pending set still needs the contract's `set_source`, so it carries
`legacy-installer:<sha256 of adopt_inventory.json>`: the pin identifies the
tracked evidence document the set was rendered from (the owner can reproduce
it with `sha256sum adopt_inventory.json`). It is not a claim about payload
bytes, and the set stays unadoptable until the evidence is really complete.

The repo stock backup `6ae95ac5…` is OEM-derived bytes that the managed
package never carries. It is emitted only as a restore candidate the inventory
declares explicitly (`kind: stock-backup` plus
`explicit_restore_candidate: true`); the generator never picks it on its own,
and the declared `artifact` must be a git-tracked path inside the repository
that is re-hashed here, so a pin the tracked bytes do not produce is a failed
gate, not a fallback: an ignored or untracked file is never evidence. When the
owner's `backup/latest` holds different bytes, pass
`--restore-sha256`/`--restore-source`/`--restore-size` so the emitted mapping
names their own file.

Fail-closed list: missing/invalid pins, an unknown input schema, duplicate set
ids, duplicate paths, duplicate patched host hashes, a tracked patched hash
without a restore variant, a restore candidate that is not declared, a captured
set without its production-eligible intake link, a stock candidate that is not
backed by its git-tracked artifact, and a missing restore source.

Modes:

  (default)   Render the catalog into --catalog and validate it.
  --validate  Re-read the emitted catalog, run the contract rules plus the
              cross-field and evidence checks, and print PASS/FAIL.

The JSON Schema subset validator is first-party on purpose: the package gate
runs offline and carries no third-party `jsonschema` dependency.
"""

from __future__ import annotations

import argparse
import hashlib
import json
import re
import subprocess
import sys
from pathlib import Path
from typing import Any, Iterable

PACKAGE = Path(__file__).resolve().parent
REPO = PACKAGE.parents[2]
DEFAULT_INVENTORY = PACKAGE / "adopt_inventory.json"
DEFAULT_PRIORS = PACKAGE / "legacy_priors.json"
DEFAULT_VENDOR_PINS = PACKAGE / "vendor_pins.json"
DEFAULT_INTAKE = PACKAGE / "legacy_assets.json"
DEFAULT_CATALOG = PACKAGE / "legacy_catalog.json"
DEFAULT_SCHEMA = (PACKAGE.parents[1] / "manager" / "contract"
                  / "adoption-catalog-v2.schema.json")

INVENTORY_SCHEMA = 2
PRIORS_SCHEMA = 1
VENDOR_PINS_SCHEMA = 1
INTAKE_SCHEMA = 1

HEX64 = re.compile(r"^[0-9a-f]{64}$")
OCTAL = re.compile(r"^0?[0-7]{3,4}$")
CATALOG_ID = re.compile(r"^(?!.*\.\.)[a-z0-9](?:[a-z0-9.-]{0,62}[a-z0-9])?$")
SET_ID = re.compile(r"^[a-z0-9.-]{1,64}$")
SERVICE = re.compile(r"^(?!-)(?:[A-Za-z0-9:_.@-]+\.service)?$")
PROBE_PROCESS = re.compile(r"^[A-Za-z0-9_.-]{1,64}$")
INT_SET_SOURCE = re.compile(
    r"^(?:capture-pending|(?:owner-asset|legacy-installer):[0-9a-f]{64})$")
PIN_SOURCE = re.compile(r"^(?:legacy_priors|vendor_pins):(.+)$")
RW_DATA = re.compile(
    r"^(?!.*//)(?!.*(?:^|/)[.]{1,2}(?:/|$))(?!.*[%?#])/rw_data/[^/](?:.*[^/])?$")
SYSTEMD_UNIT = re.compile(r"^/etc/systemd/system/(?!\.\.?$)[^/]+$")

CAPTURE_STATUSES = ("captured", "capture-pending")
# The documented intake enum: `legacy_assets.json` `policy.capture_status_values`
# and `legacy_assets.py` CAPTURE_STATUSES. A captured catalog set is only
# honest when its linked intake set is one of the production-eligible members;
# `vendor-pin`, `capture-pending` and `lab-only` never become a captured set.
INTAKE_CAPTURE_STATUSES = ("owner-provided", "installer-prior", "vendor-pin",
                           "capture-pending", "lab-only")
PRODUCTION_INTAKE_STATUSES = ("owner-provided", "installer-prior")
ADOPTION_ROLES = ("files", "external", "a2", "unresolved")
RESTORE_KINDS = ("stock-backup", "owner-backup", "media")
NOT_A_FILE_KEYS = ("any_of", "sha256_prefix")
INVENTORY_KEYS = ("schema", "status", "firmware", "notes", "legacy_id",
                  "package", "lineage", "display_name", "inventory_path",
                  "service", "service_probe", "restore_source", "provides",
                  "migration", "owner_data", "host_component", "components",
                  "sets", "host_variants", "restore_variants", "layer_backups")
ANNOTATIONS = {"description", "default", "title", "$schema", "$id", "$defs",
               "$comment"}
MAX_REPORTED_DIFFS = 12


class CatalogError(RuntimeError):
    """One fail-closed catalog finding."""


def require(condition: bool, message: str) -> None:
    if not condition:
        raise CatalogError(message)


def check_keys(raw: dict[str, Any], allowed: tuple[str, ...], where: str) -> None:
    """Reject an unknown key so a typo can never silently skip a rule."""
    extra = sorted(set(raw) - set(allowed))
    require(not extra, f"{where}: unknown key(s) {extra} (allowed: {list(allowed)})")


def read_json(path: Path, label: str) -> tuple[dict[str, Any], bytes]:
    try:
        raw = path.read_bytes()
    except OSError as exc:
        raise CatalogError(f"{label}: cannot read {path}: {exc}") from exc
    try:
        value = json.loads(raw)
    except json.JSONDecodeError as exc:
        raise CatalogError(f"{label}: invalid JSON in {path}: {exc}") from exc
    require(isinstance(value, dict), f"{label}: top level must be an object")
    return value, raw


def sha256_bytes(data: bytes) -> str:
    return hashlib.sha256(data).hexdigest()


def canonical(value: Any) -> str:
    return json.dumps(value, indent=2, sort_keys=True, ensure_ascii=False)


def parse_mode(raw: Any, where: str) -> int:
    if isinstance(raw, bool):
        raise CatalogError(f"{where}: mode must be octal text or an integer")
    if isinstance(raw, int):
        require(0 <= raw <= 0o7777, f"{where}: mode {raw} is outside 0o7777")
        return raw
    require(isinstance(raw, str) and OCTAL.fullmatch(raw.strip()) is not None,
            f"{where}: mode must be octal text such as '0755'")
    mode = int(raw.strip(), 8)
    require(mode <= 0o7777, f"{where}: mode {raw!r} is outside 0o7777")
    return mode


def parse_pin(entry: Any, where: str) -> tuple[str, int]:
    require(isinstance(entry, dict), f"{where}: pin entry must be an object")
    digest = entry.get("sha256")
    require(isinstance(digest, str) and HEX64.fullmatch(digest) is not None,
            f"{where}: sha256 must be 64 lowercase hex characters")
    size = entry.get("size")
    require(isinstance(size, int) and not isinstance(size, bool) and size >= 0,
            f"{where}: size must be a non-negative integer")
    return digest, size


def under(path: str, prefix: str) -> bool:
    return path == prefix or path.startswith(prefix + "/")


def check_contract_path(value: Any, where: str) -> str:
    """Absolute path with no '.'/'..'/empty component and no URL escape."""
    require(isinstance(value, str) and value, f"{where}: path is empty")
    require("\0" not in value, f"{where}: path contains NUL")
    require("//" not in value, f"{where}: path has an empty component: {value}")
    require(not value.endswith("/"), f"{where}: path has a trailing '/': {value}")
    require(not any(ch in value for ch in "%?#"),
            f"{where}: path has a URL escape/query/fragment: {value}")
    require(value.startswith("/"), f"{where}: path is not absolute: {value}")
    for part in value.split("/")[1:]:
        require(part not in (".", ".."),
                f"{where}: path has a '.'/'..' component: {value}")
    return value


# --- JSON Schema subset ------------------------------------------------------
# Only the keywords the shipped adoption contract uses. Kept first-party so the
# offline package gate never needs the third-party `jsonschema` package.
class SchemaError(Exception):
    """One schema violation, with the instance path that produced it."""


def resolve_ref(root: Any, ref: str) -> Any:
    if not ref.startswith("#/"):
        raise SchemaError(f"unsupported $ref {ref!r}")
    node = root
    for part in ref[2:].split("/"):
        if not isinstance(node, dict) or part not in node:
            raise SchemaError(f"dangling $ref {ref!r}")
        node = node[part]
    return node


def type_matches(value: Any, name: str) -> bool:
    if name == "object":
        return isinstance(value, dict)
    if name == "array":
        return isinstance(value, list)
    if name == "string":
        return isinstance(value, str)
    if name == "integer":
        return isinstance(value, int) and not isinstance(value, bool)
    if name == "number":
        return isinstance(value, (int, float)) and not isinstance(value, bool)
    if name == "boolean":
        return isinstance(value, bool)
    if name == "null":
        return value is None
    raise SchemaError(f"unsupported type {name!r}")


def schema_error(schema: Any, value: Any, root: Any, path: str) -> None:
    if not isinstance(schema, dict):
        raise SchemaError(f"{path}: schema node is not an object")
    if "$ref" in schema:
        schema_error(resolve_ref(root, schema["$ref"]), value, root, path)
    for keyword, sub in schema.items():
        if keyword == "$ref" or keyword in ANNOTATIONS:
            continue
        if keyword == "type":
            names = [sub] if isinstance(sub, str) else sub
            if not any(type_matches(value, name) for name in names):
                raise SchemaError(f"{path}: expected type {sub}, got {value!r}")
        elif keyword == "const":
            if value != sub:
                raise SchemaError(f"{path}: expected const {sub!r}, got {value!r}")
        elif keyword == "enum":
            if value not in sub:
                raise SchemaError(f"{path}: {value!r} is not one of {sub}")
        elif keyword == "pattern":
            if not isinstance(value, str) or re.fullmatch(sub, value) is None:
                raise SchemaError(f"{path}: {value!r} does not match {sub!r}")
        elif keyword == "minimum":
            if isinstance(value, (int, float)) and not isinstance(value, bool) \
                    and value < sub:
                raise SchemaError(f"{path}: {value} is below {sub}")
        elif keyword == "maximum":
            if isinstance(value, (int, float)) and not isinstance(value, bool) \
                    and value > sub:
                raise SchemaError(f"{path}: {value} is above {sub}")
        elif keyword == "required":
            if isinstance(value, dict):
                missing = [name for name in sub if name not in value]
                if missing:
                    raise SchemaError(f"{path}: missing required {missing}")
        elif keyword == "properties":
            if isinstance(value, dict):
                for name, node in sub.items():
                    if name in value:
                        schema_error(node, value[name], root, f"{path}.{name}")
        elif keyword == "additionalProperties":
            if not isinstance(value, dict):
                continue
            known = set(schema.get("properties") or {})
            extras = [name for name in value if name not in known]
            if sub is False:
                if extras:
                    raise SchemaError(f"{path}: additional properties {extras}")
            elif isinstance(sub, dict):
                for name in extras:
                    schema_error(sub, value[name], root, f"{path}.{name}")
        elif keyword == "propertyNames":
            if isinstance(value, dict):
                for name in value:
                    schema_error(sub, name, root, f"{path}[{name!r}]")
        elif keyword == "items":
            if isinstance(value, list):
                for index, item in enumerate(value):
                    schema_error(sub, item, root, f"{path}[{index}]")
        elif keyword == "minItems":
            if isinstance(value, list) and len(value) < sub:
                raise SchemaError(f"{path}: fewer than {sub} item(s)")
        elif keyword == "anyOf":
            failures = []
            for node in sub:
                try:
                    schema_error(node, value, root, path)
                except SchemaError as exc:
                    failures.append(str(exc))
                else:
                    break
            else:
                raise SchemaError(f"{path}: no anyOf branch matched: {failures}")
        else:
            raise SchemaError(f"{path}: unsupported schema keyword {keyword!r}")


def schema_findings(document: Any, schema: Any) -> list[str]:
    try:
        schema_error(schema, document, schema, "$")
    except SchemaError as exc:
        return [f"contract: {exc}"]
    return []


# --- evidence ----------------------------------------------------------------
def reject_forbidden_keys(value: Any, path: str = "$") -> list[str]:
    """Schema 1 per-file `any_of`/prefix matching never reaches the catalog."""
    findings: list[str] = []
    if isinstance(value, dict):
        for key, item in value.items():
            if key in NOT_A_FILE_KEYS:
                findings.append(
                    f"{path}: {key} is schema-1 hash matching; a set is one "
                    f"complete captured file list")
            findings.extend(reject_forbidden_keys(item, f"{path}.{key}"))
    elif isinstance(value, list):
        for index, item in enumerate(value):
            findings.extend(reject_forbidden_keys(item, f"{path}[{index}]"))
    return findings


def resolve_pins(name: str, source: Any, priors: dict[str, Any],
                 vendor_pins: dict[str, Any]) -> dict[str, int]:
    """The accepted (sha256 -> size) pins for one inventory component."""
    if source == "none":
        return {}
    match = PIN_SOURCE.fullmatch(source) if isinstance(source, str) else None
    require(match is not None,
            f"{name}: pin_source must be legacy_priors:<key>, vendor_pins:<key> "
            f"or none (got {source!r})")
    kind, key = source.split(":", 1)
    if kind == "legacy_priors":
        entries = (priors.get("files") or {}).get(key)
        require(isinstance(entries, list) and entries,
                f"{name}: pin_source names no legacy_priors.json entry {key!r}")
        pins: dict[str, int] = {}
        for index, entry in enumerate(entries, 1):
            digest, size = parse_pin(entry, f"{name}: legacy_priors {key!r} #{index}")
            if entry.get("provisional"):
                # A provisional in-tree build is recorded evidence, never a
                # production pin, so it is parsed and then dropped.
                continue
            pins[digest] = size
        require(pins, f"{name}: legacy_priors {key!r} carries no usable pin")
        return pins
    record = (vendor_pins.get("files") or {}).get(key)
    require(isinstance(record, dict),
            f"{name}: pin_source names no vendor_pins.json entry {key!r}")
    digest, size = parse_pin(record, f"{name}: vendor_pins {key!r}")
    return {digest: size}


def load_evidence(args: argparse.Namespace) -> dict[str, Any]:
    inventory, inventory_bytes = read_json(args.inventory, "adopt inventory")
    check_keys(inventory, INVENTORY_KEYS, "adopt inventory")
    priors, _ = read_json(args.priors, "legacy priors")
    vendor_pins, _ = read_json(args.vendor_pins, "vendor pins")
    intake, _ = read_json(args.intake, "legacy intake")
    for label, document, expected in (
            ("adopt inventory", inventory, INVENTORY_SCHEMA),
            ("legacy priors", priors, PRIORS_SCHEMA),
            ("vendor pins", vendor_pins, VENDOR_PINS_SCHEMA),
            ("legacy intake", intake, INTAKE_SCHEMA)):
        require(document.get("schema") == expected,
                f"{label}: schema must be {expected} (got "
                f"{document.get('schema')!r}); an unknown schema is never guessed")
    return {"inventory": inventory, "inventory_bytes": inventory_bytes,
            "priors": priors, "vendor_pins": vendor_pins, "intake": intake}


def resolve_components(evidence: dict[str, Any]) -> dict[str, dict[str, Any]]:
    inventory = evidence["inventory"]
    priors = evidence["priors"]
    vendor_pins = evidence["vendor_pins"]
    components: dict[str, dict[str, Any]] = {}
    for index, raw in enumerate(inventory.get("components") or [], 1):
        require(isinstance(raw, dict), f"component #{index}: must be an object")
        name = raw.get("name")
        check_keys(raw, ("name", "path", "adoption", "pin_source", "mode",
                         "reason", "provenance", "notes"),
                   f"component #{index}")
        require(isinstance(name, str) and name,
                f"component #{index}: 'name' is required")
        require(name not in components, f"component {name}: duplicate component")
        role = raw.get("adoption")
        require(role in ADOPTION_ROLES,
                f"component {name}: adoption {role!r} is not one of "
                f"{list(ADOPTION_ROLES)}")
        path = check_contract_path(raw.get("path"), f"component {name} path")
        if role == "external":
            require(SYSTEMD_UNIT.fullmatch(path) is not None,
                    f"component {name}: an external file must be an exact "
                    f"/etc/systemd/system/<unit> path (got {path})")
        elif role == "files":
            require(RW_DATA.fullmatch(path) is not None,
                    f"component {name}: a managed file must live under /rw_data "
                    f"(got {path})")
        elif role == "a2":
            require(path.startswith("/app/"),
                    f"component {name}: an A2 row is /app host QML (got {path})")
        pins = resolve_pins(name, raw.get("pin_source"), priors, vendor_pins)
        if role == "unresolved":
            require(not pins,
                    f"component {name}: an unresolved row cannot carry a pin")
        if role in ("files", "external"):
            require(pins, f"component {name}: an A1 row needs at least one pin")
        mode = parse_mode(raw.get("mode", 0), f"component {name} mode")
        if role in ("files", "external", "a2"):
            require(mode != 0, f"component {name}: mode is required")
        components[name] = {"name": name, "path": path, "adoption": role,
                            "pins": pins, "mode": mode,
                            "reason": raw.get("reason") or ""}
    require(components, "adopt inventory: components must not be empty")
    return components


def check_intake_agreement(components: dict[str, dict[str, Any]],
                           intake: dict[str, Any]) -> list[str]:
    """Every intake pin the inventory knows must agree, and vice versa."""
    findings: list[str] = []
    assets = {entry.get("id"): entry for entry in intake.get("assets") or []
              if isinstance(entry, dict)}
    for name, component in components.items():
        asset = assets.get(name)
        if asset is None:
            continue
        if asset.get("pin_source") == "none":
            if component["pins"]:
                findings.append(
                    f"{name}: legacy_assets.json records no pin but the "
                    f"inventory declares one")
            continue
        if not component["pins"]:
            findings.append(
                f"{name}: legacy_assets.json pins this asset but the inventory "
                f"declares no pin")
            continue
        digest = asset.get("sha256")
        size = asset.get("size")
        if component["pins"].get(digest) != size:
            findings.append(
                f"{name}: legacy_assets.json pin {str(digest)[:8]}…/{size} is not "
                f"an inventory pin")
        try:
            mode = parse_mode(asset.get("mode"), f"{name}: intake mode")
        except CatalogError as exc:
            findings.append(str(exc))
        else:
            if mode != component["mode"]:
                findings.append(
                    f"{name}: legacy_assets.json mode 0{mode:o} disagrees with "
                    f"the inventory mode 0{component['mode']:o}")
    return findings


def git_tracks(path: Path) -> bool:
    """Whether git really tracks `path` inside the repository.

    `git ls-files --error-unmatch` runs with an argument list — never a shell
    string — so a declared artifact path can never inject a command. Exit 1 is
    git's documented "no pathspec matched"; any other failure means tracking
    cannot be proven here, and an unprovable gate is a stop, not a pass.
    """
    root = REPO.resolve()
    resolved = path.resolve()
    if not under(str(resolved), str(root)):
        return False
    relative = resolved.relative_to(root).as_posix()
    try:
        result = subprocess.run(
            ["git", "-C", str(root), "ls-files", "--error-unmatch", "--",
             relative],
            capture_output=True, text=True)
    except OSError as exc:
        raise CatalogError(
            f"cannot prove {relative} is git-tracked: git cannot be run "
            f"here: {exc}") from exc
    if result.returncode == 0:
        return True
    if result.returncode == 1:
        return False
    raise CatalogError(
        f"cannot prove {relative} is git-tracked: git exited "
        f"{result.returncode}: {result.stderr.strip()}")


def verify_restore_artifact(ident: str, artifact: Any, kind: str, digest: str,
                            size: int, mode: int) -> None:
    """Prove a declared restore candidate against the artifact it was hashed from.

    The repo stock backup is OEM-derived bytes the managed package never
    carries, so emitting its pin is only honest when the declared artifact is a
    git-tracked repository path that is re-hashed here and agrees. An ignored
    or untracked in-repo file is not evidence, a missing or different artifact
    is a failed gate, never a fallback: the owner regenerates with
    `--restore-sha256/--restore-source/--restore-size` for their own file.
    An owner backup or a `/media` medium is not in the tree, so its artifact is
    checked only when it is present.
    """
    if artifact is None or artifact == "":
        require(kind != "stock-backup",
                f"restore variant {ident}: a stock-backup candidate needs the "
                f"tracked 'artifact' it was hashed from")
        return
    require(isinstance(artifact, str),
            f"restore variant {ident}: artifact must be a path")
    path = Path(artifact)
    if not path.is_absolute():
        path = REPO / path
    resolved = path.resolve()
    if kind == "stock-backup":
        require(under(str(resolved), str(REPO.resolve())),
                f"restore variant {ident}: a stock-backup artifact must be "
                f"inside the repository (got {artifact})")
    if not path.is_file():
        require(kind != "stock-backup",
                f"restore variant {ident}: tracked artifact {artifact} is "
                f"missing; hash it into the tracked evidence before emitting "
                f"a stock restore candidate")
        return
    if kind == "stock-backup":
        require(git_tracks(path),
                f"restore variant {ident}: stock-backup artifact {artifact} "
                f"is not git-tracked; an ignored or untracked file is not "
                f"tracked evidence for the emitted pin")
    actual = sha256_bytes(path.read_bytes())
    require(actual == digest,
            f"restore variant {ident}: artifact {artifact} hashes to "
            f"{actual[:8]}…, not the declared {digest[:8]}…")
    actual_size = path.stat().st_size
    require(actual_size == size,
            f"restore variant {ident}: artifact {artifact} is {actual_size} "
            f"bytes, not the declared {size}")
    actual_mode = path.stat().st_mode & 0o7777
    require(actual_mode == mode,
            f"restore variant {ident}: artifact {artifact} is "
            f"0{actual_mode:o}, not the declared 0{mode:o}")


def resolve_restores(inventory: dict[str, Any]) -> dict[str, dict[str, Any]]:
    inventory_path = inventory.get("inventory_path")
    restores: dict[str, dict[str, Any]] = {}
    for index, raw in enumerate(inventory.get("restore_variants") or [], 1):
        require(isinstance(raw, dict), f"restore variant #{index}: not an object")
        check_keys(raw, ("id", "kind", "sha256", "size", "mode", "source",
                         "explicit_restore_candidate", "artifact", "notes"),
                   f"restore variant #{index}")
        ident = raw.get("id")
        require(isinstance(ident, str) and ident,
                f"restore variant #{index}: 'id' is required")
        require(ident not in restores, f"restore variant {ident}: duplicate id")
        digest, size = parse_pin(raw, f"restore variant {ident}")
        mode = parse_mode(raw.get("mode"), f"restore variant {ident} mode")
        source = check_contract_path(raw.get("source"),
                                     f"restore variant {ident} source")
        require(under(source, inventory_path) or under(source, "/media"),
                f"restore variant {ident}: source {source} must live under the "
                f"inventory ({inventory_path}) or /media")
        kind = raw.get("kind")
        require(kind in RESTORE_KINDS,
                f"restore variant {ident}: kind {kind!r} is not one of "
                f"{list(RESTORE_KINDS)}")
        explicit = raw.get("explicit_restore_candidate") is True
        if kind == "stock-backup":
            require(explicit,
                    f"restore variant {ident}: the repo stock backup is only an "
                    f"explicit restore candidate (set "
                    f"'explicit_restore_candidate': true)")
        verify_restore_artifact(ident, raw.get("artifact"), kind, digest, size,
                                mode)
        restores[ident] = {"id": ident, "kind": kind, "sha256": digest,
                           "size": size, "mode": mode, "source": source,
                           "explicit": explicit,
                           "artifact": raw.get("artifact") or ""}
    return restores


def resolve_probe(inventory: dict[str, Any]) -> Any:
    probe = inventory.get("service_probe")
    if probe is None:
        return None
    require(isinstance(probe, dict), "service_probe: must be an object or null")
    require(set(probe) <= {"port", "process"},
            f"service_probe: unknown keys {sorted(set(probe) - {'port', 'process'})}")
    require(bool(probe), "service_probe: declare a port, a process or null")
    port = probe.get("port")
    if port is not None:
        require(isinstance(port, int) and not isinstance(port, bool)
                and 1 <= port <= 65535,
                f"service_probe: port {port!r} is not 1..65535")
    process = probe.get("process")
    if process is not None:
        require(isinstance(process, str) and PROBE_PROCESS.fullmatch(process),
                f"service_probe: process {process!r} is not a process name")
    return probe


def resolve_identity(inventory: dict[str, Any]) -> dict[str, Any]:
    identity: dict[str, Any] = {}
    for field in ("legacy_id", "package"):
        value = inventory.get(field)
        require(isinstance(value, str) and CATALOG_ID.fullmatch(value),
                f"adopt inventory: {field} {value!r} is not one path component")
        identity[field] = value
    for field in ("lineage", "display_name"):
        value = inventory.get(field)
        require(isinstance(value, str) and value,
                f"adopt inventory: {field} is required")
        identity[field] = value
    inventory_path = check_contract_path(inventory.get("inventory_path"),
                                         "adopt inventory: inventory_path")
    require(RW_DATA.fullmatch(inventory_path) is not None,
            f"adopt inventory: inventory_path {inventory_path} must be a "
            f"directory under /rw_data")
    identity["inventory_path"] = inventory_path
    service = inventory.get("service", "")
    require(isinstance(service, str) and SERVICE.fullmatch(service),
            f"adopt inventory: service {service!r} is not a systemd unit name")
    identity["service"] = service
    identity["service_probe"] = resolve_probe(inventory)
    restore_source = check_contract_path(inventory.get("restore_source"),
                                         "adopt inventory: restore_source")
    require(under(restore_source, inventory_path)
            or under(restore_source, "/media"),
            f"adopt inventory: restore_source {restore_source} must live under "
            f"the inventory or /media")
    identity["restore_source"] = restore_source
    provides = inventory.get("provides") or []
    require(isinstance(provides, list),
            "adopt inventory: provides must be a list")
    for entry in provides:
        require(isinstance(entry, (str, dict)),
                f"adopt inventory: provides entry {entry!r} is neither a "
                f"string nor an object")
    identity["provides"] = provides
    migration = inventory.get("migration", {})
    require(isinstance(migration, dict),
            "adopt inventory: migration must be an object")
    identity["migration"] = migration
    return identity


def resolve_sets(evidence: dict[str, Any], components: dict[str, dict[str, Any]],
                 identity: dict[str, Any], inventory_digest: str
                 ) -> tuple[list[dict[str, Any]], list[dict[str, Any]],
                            dict[str, list[dict[str, str]]]]:
    """Return (emitted sets, withheld sets, A2 exclusions) fail-closed."""
    inventory = evidence["inventory"]
    intake = evidence["intake"]
    inventory_path = identity["inventory_path"]
    intake_sets = {entry.get("set_id"): entry for entry in intake.get("sets") or []
                   if isinstance(entry, dict)}
    emitted: list[dict[str, Any]] = []
    withheld: list[dict[str, Any]] = []
    excluded_sets: dict[str, list[dict[str, str]]] = {}
    seen_ids: set[str] = set()
    for index, raw in enumerate(inventory.get("sets") or [], 1):
        require(isinstance(raw, dict), f"set #{index}: must be an object")
        set_id = raw.get("set_id")
        check_keys(raw, ("set_id", "intake_set_id", "label", "capture_status",
                         "set_source", "production", "members", "blocked_by",
                         "notes"), f"set #{index}")
        require(isinstance(set_id, str) and SET_ID.fullmatch(set_id) is not None,
                f"set #{index}: set_id {set_id!r} must match {SET_ID.pattern}")
        require(set_id not in seen_ids, f"set {set_id}: duplicate set_id")
        seen_ids.add(set_id)
        status = raw.get("capture_status")
        require(status in CAPTURE_STATUSES,
                f"set {set_id}: capture_status {status!r} is not one of "
                f"{list(CAPTURE_STATUSES)}")
        set_source = raw.get("set_source", "capture-pending")
        require(isinstance(set_source, str) and INT_SET_SOURCE.fullmatch(set_source),
                f"set {set_id}: set_source {set_source!r} must be "
                f"'capture-pending', 'owner-asset:<sha256>' or "
                f"'legacy-installer:<sha256>'")
        blocked_by = raw.get("blocked_by") or []
        require(isinstance(blocked_by, list),
                f"set {set_id}: blocked_by must be a list")
        members = raw.get("members") or []
        require(isinstance(members, list) and members,
                f"set {set_id}: members must be a non-empty list")

        files: list[dict[str, Any]] = []
        external: list[dict[str, Any]] = []
        excluded: list[dict[str, str]] = []
        paths: set[str] = set()
        member_shas: set[str] = set()
        for member in members:
            require(isinstance(member, dict),
                    f"set {set_id}: every member must be an object")
            check_keys(member, ("component", "sha256"), f"set {set_id} member")
            name = member.get("component")
            component = components.get(name)
            require(component is not None,
                    f"set {set_id}: member component {name!r} is not in the "
                    f"inventory")
            digest = member.get("sha256")
            require(isinstance(digest, str) and HEX64.fullmatch(digest) is not None,
                    f"set {set_id}: member {name} needs a full sha256")
            size = component["pins"].get(digest)
            require(size is not None,
                    f"set {set_id}: {digest[:8]}… is not a recorded pin for "
                    f"{name}; a set never carries an inferred hash")
            role = component["adoption"]
            if role == "a2":
                excluded.append({"path": component["path"],
                                 "reason": component["reason"]
                                 or "host QML under /app is A2 `migrate`"})
                continue
            require(role in ("files", "external"),
                    f"set {set_id}: member {name} is {role}; only a pinned A1 "
                    f"row can be part of a captured set")
            entry = {"path": component["path"], "sha256": digest,
                     "size": size, "mode": component["mode"]}
            require(entry["path"] not in paths,
                    f"set {set_id}: path {entry['path']} is declared twice")
            paths.add(entry["path"])
            member_shas.add(digest)
            if role == "external":
                require(not under(entry["path"], inventory_path),
                        f"set {set_id}: external file {entry['path']} is inside "
                        f"the inventory; declare it as a managed file")
                external.append(entry)
            else:
                require(under(entry["path"], inventory_path),
                        f"set {set_id}: managed file {entry['path']} is outside "
                        f"the inventory")
                files.append(entry)

        intake_id = raw.get("intake_set_id")
        intake_set = None
        if intake_id is not None:
            require(isinstance(intake_id, str) and intake_id,
                    f"set {set_id}: intake_set_id {intake_id!r} must be a "
                    f"legacy_assets.json set id")
            intake_set = intake_sets.get(intake_id)
            require(intake_set is not None,
                    f"set {set_id}: intake_set_id "
                    f"{raw.get('intake_set_id')!r} is not a legacy_assets.json set")
        if status == "captured":
            require(not blocked_by,
                    f"set {set_id}: claims captured but still lists blocked_by "
                    f"{blocked_by}; capture-pending is never promoted")
            require(set_source != "capture-pending",
                    f"set {set_id}: a captured set needs the recorded "
                    f"owner-asset/legacy-installer pin, not 'capture-pending'")
            require(files,
                    f"set {set_id}: a captured set needs at least one pinned "
                    f"file inside the inventory")
            # A2 members (host QML) are recorded and reported with their
            # reason, exactly like packages/wifi1b's generator: A1 adoption
            # never touches /app, so an A2 row neither joins the set nor
            # blocks it. A set whose members are *all* A2 has no A1 file list
            # and is withheld below.
            #
            # The intake link is mandatory here: it is the only thing that
            # makes the intake evidence checks run, so an absent link would
            # otherwise promote the set on the inventory alone.
            require(intake_set is not None,
                    f"set {set_id}: claims captured but carries no "
                    f"'intake_set_id' link; a captured set requires its "
                    f"legacy_assets.json set so the intake evidence is checked")
            intake_status = intake_set.get("capture_status")
            require(intake_status in INTAKE_CAPTURE_STATUSES,
                    f"set {set_id}: legacy_assets.json capture_status "
                    f"{intake_status!r} is not one of "
                    f"{list(INTAKE_CAPTURE_STATUSES)}")
            require(intake_status in PRODUCTION_INTAKE_STATUSES,
                    f"set {set_id}: claims captured but legacy_assets.json "
                    f"records capture_status {intake_status!r}; a captured "
                    f"set needs {list(PRODUCTION_INTAKE_STATUSES)}, never "
                    f"'lab-only', 'vendor-pin' or 'capture-pending'")
            if "production" in intake_set:
                require(intake_set.get("production") is True,
                        f"set {set_id}: claims captured but legacy_assets.json "
                        f"production is {intake_set.get('production')!r}; a "
                        f"captured set needs the intake set marked production")
            require(not intake_set.get("blocked_by"),
                    f"set {set_id}: legacy_assets.json still lists blockers "
                    f"for this set")
        else:
            if intake_set is not None:
                require(not intake_set.get("production"),
                        f"set {set_id}: capture-pending cannot be a production "
                        f"set in legacy_assets.json")
            if set_source == "capture-pending":
                set_source = f"legacy-installer:{inventory_digest}"
        if set_source.startswith("owner-asset:"):
            pinned = set_source.split(":", 1)[1]
            require(pinned in member_shas,
                    f"set {set_id}: an owner-asset pin must name a pinned member "
                    f"of this set ({pinned[:8]}… is not one)")
        if intake_set is not None:
            for name, value in sorted((intake_set.get("members") or {}).items()):
                component = components.get(name)
                if component is None or component["adoption"] == "a2":
                    continue
                require(isinstance(value, dict)
                        and value.get("sha256") in member_shas,
                        f"set {set_id}: legacy_assets.json member {name} is not a "
                        f"member of this catalog set")
        files.sort(key=lambda item: item["path"])
        external.sort(key=lambda item: item["path"])
        if not files:
            reasons = list(blocked_by) or [item["reason"] for item in excluded]
            withheld.append({"set_id": set_id, "status": status,
                             "reasons": reasons or [
                                 "no A1-adoptable file is pinned for this set"]})
            continue
        excluded_sets[set_id] = excluded
        emitted.append({"set_id": set_id, "set_source": set_source,
                        "capture_status": status, "files": files,
                        "external_files": external, "owner_links": [],
                        "owner_data": list(inventory.get("owner_data") or []),
                        "accounts": []})
    require(emitted,
            "adopt inventory: no set is representable as a captured A1 file "
            "list; a catalog is not written")
    return emitted, withheld, excluded_sets


def resolve_host_variants(evidence: dict[str, Any],
                          restores: dict[str, dict[str, Any]],
                          override: dict[str, Any] | None
                          ) -> tuple[list[dict[str, Any]], list[str]]:
    inventory = evidence["inventory"]
    priors = evidence["priors"]
    host_component = inventory.get("host_component")
    tracked: set[str] = set()
    if host_component:
        entries = (priors.get("files") or {}).get(host_component)
        require(isinstance(entries, list) and entries,
                f"host_component {host_component!r} is not in legacy_priors.json")
        for index, entry in enumerate(entries, 1):
            digest, _ = parse_pin(entry, f"{host_component} prior #{index}")
            if not entry.get("provisional"):
                tracked.add(digest)
    variants: list[dict[str, Any]] = []
    kinds: set[str] = set()
    seen: set[str] = set()
    for raw in inventory.get("host_variants") or []:
        require(isinstance(raw, dict), "host variant: not an object")
        check_keys(raw, ("variant", "patched_sha256", "restore", "evidence"),
                   "host variant")
        patched = raw.get("patched_sha256")
        require(isinstance(patched, str) and HEX64.fullmatch(patched) is not None,
                f"host variant: patched_sha256 {patched!r} is not a sha256")
        require(patched not in seen,
                f"host variant: patched_sha256 {patched[:8]}… is mapped more than "
                f"once; one patched host hash has exactly one restore variant")
        seen.add(patched)
        if tracked:
            require(patched in tracked,
                    f"host variant: patched_sha256 {patched[:8]}… is not a "
                    f"tracked {host_component} prior")
        restore_id = raw.get("restore")
        restored = restores.get(restore_id)
        require(restored is not None,
                f"host variant {patched[:8]}…: restore {restore_id!r} is not a "
                f"declared restore variant; the restore source is required")
        kinds.add(restored["kind"])
        if override is not None:
            entry = {"patched_sha256": patched,
                     "restore_sha256": override["sha256"],
                     "restore_source": override["source"],
                     "size": override["size"], "mode": override["mode"]}
        else:
            require(restored["kind"] != "stock-backup" or restored["explicit"],
                    f"host variant {patched[:8]}…: the repo stock backup is only "
                    f"an explicit restore candidate")
            entry = {"patched_sha256": patched,
                     "restore_sha256": restored["sha256"],
                     "restore_source": restored["source"],
                     "size": restored["size"], "mode": restored["mode"]}
        variants.append(entry)
    if tracked:
        missing = sorted(tracked - seen)
        require(not missing,
                f"host variants: tracked patched hash(es) "
                f"{', '.join(item[:8] + '…' for item in missing)} have no restore "
                f"variant")
    variants.sort(key=lambda item: item["patched_sha256"])
    return variants, sorted(kinds)


def parse_override(args: argparse.Namespace) -> dict[str, Any] | None:
    if args.restore_sha256 is None and args.restore_source is None:
        return None
    require(args.restore_sha256 is not None and args.restore_source is not None,
            "--restore-sha256 and --restore-source go together; a restore "
            "source is never half specified")
    require(HEX64.fullmatch(args.restore_sha256) is not None,
            f"--restore-sha256 {args.restore_sha256!r} is not 64 lowercase hex")
    source = check_contract_path(args.restore_source, "--restore-source")
    require(isinstance(args.restore_size, int) and args.restore_size > 0,
            "--restore-size is required with --restore-sha256/--restore-source")
    return {"sha256": args.restore_sha256, "source": source,
            "size": args.restore_size,
            "mode": parse_mode(args.restore_mode, "--restore-mode")}


def build_catalog(evidence: dict[str, Any], override: dict[str, Any] | None
                  ) -> tuple[dict[str, Any], dict[str, Any]]:
    inventory = evidence["inventory"]
    identity = resolve_identity(inventory)
    components = resolve_components(evidence)
    findings = check_intake_agreement(components, evidence["intake"])
    require(not findings, "; ".join(findings))
    inventory_digest = sha256_bytes(evidence["inventory_bytes"])
    sets, withheld, excluded = resolve_sets(evidence, components, identity,
                                            inventory_digest)
    restores = resolve_restores(inventory)
    variants, kinds = resolve_host_variants(evidence, restores, override)
    package = {"legacy_id": identity["legacy_id"],
               "package": identity["package"],
               "lineage": identity["lineage"],
               "display_name": identity["display_name"],
               "inventory_path": identity["inventory_path"],
               "service": identity["service"],
               "service_probe": identity["service_probe"],
               "sets": sets,
               "host_variants": variants,
               "restore_source": identity["restore_source"],
               "migration": identity["migration"],
               "provides": identity["provides"]}
    catalog = {"schema": 2, "packages": [package]}
    report = {
        "package": f"{identity['legacy_id']} -> {identity['package']}",
        "display_name": identity["display_name"],
        "inventory_path": identity["inventory_path"],
        "service": identity["service"],
        "service_probe": identity["service_probe"],
        "sets": [{"set_id": entry["set_id"],
                  "capture_status": entry["capture_status"],
                  "set_source": entry["set_source"],
                  "files": len(entry["files"]),
                  "external_files": len(entry["external_files"]),
                  "a2_excluded": excluded.get(entry["set_id"], [])}
                 for entry in sets],
        "withheld_sets": withheld,
        "host_variants": len(variants),
        "restore": {"restore_source": identity["restore_source"],
                    "host_variants_from": ("cli-override" if override is not None
                                           else "tracked-evidence"),
                    "kinds": kinds,
                    "inventory_sha256": inventory_digest,
                    "note": ("the owner's own restore file is pinned by this "
                             "run's override" if override is not None else
                             ("the restore pin is the tracked stock-backup "
                              "artifact: if your backup/latest holds different "
                              "bytes, rerun with --restore-sha256 "
                              "--restore-source --restore-size"
                              if "stock-backup" in kinds else
                              "the restore pin comes from the tracked "
                              "evidence"))},
        "capture_pending": [entry["set_id"] for entry in sets
                            if entry["capture_status"] != "captured"],
        "captured": [entry["set_id"] for entry in sets
                     if entry["capture_status"] == "captured"],
    }
    return catalog, report


# --- validation --------------------------------------------------------------
def cross_field_findings(catalog: dict[str, Any]) -> list[str]:
    """The contract rules JSON Schema cannot express (mirrors `adopt.rs`)."""
    findings: list[str] = []
    ids: set[str] = set()
    names: set[str] = set()
    for index, package in enumerate(catalog.get("packages") or []):
        if not isinstance(package, dict):
            continue
        where = f"packages[{index}]"
        legacy_id = package.get("legacy_id")
        name = package.get("package")
        if legacy_id in ids:
            findings.append(f"{where}: legacy_id {legacy_id!r} is duplicated")
        ids.add(legacy_id)
        if name in names:
            findings.append(f"{where}: package {name!r} is duplicated")
        names.add(name)
        inventory_path = package.get("inventory_path")
        if isinstance(inventory_path, str):
            if inventory_path == "/rw_data" \
                    or not under(inventory_path, "/rw_data"):
                findings.append(
                    f"{where}: inventory_path {inventory_path} must be a "
                    f"directory under /rw_data, never the root")
            if under(inventory_path, "/app"):
                findings.append(
                    f"{where}: inventory_path {inventory_path} is /app host "
                    f"QML; /app is A2 `migrate`")
        service = package.get("service") or ""
        restore_source = package.get("restore_source")
        if isinstance(restore_source, str) and isinstance(inventory_path, str):
            if not (under(restore_source, inventory_path)
                    or under(restore_source, "/media")):
                findings.append(
                    f"{where}: restore_source {restore_source} must live under "
                    f"the inventory or /media")
        set_ids: set[str] = set()
        for set_index, entry in enumerate(package.get("sets") or []):
            if not isinstance(entry, dict):
                continue
            set_where = f"{where}.sets[{set_index}]"
            set_id = entry.get("set_id")
            if set_id in set_ids:
                findings.append(f"{set_where}: set_id {set_id!r} is duplicated")
            set_ids.add(set_id)
            paths: set[str] = set()
            for kind in ("files", "external_files"):
                for file_index, item in enumerate(entry.get(kind) or []):
                    if not isinstance(item, dict):
                        continue
                    path = item.get("path")
                    if not isinstance(path, str):
                        continue
                    if path in paths:
                        findings.append(
                            f"{set_where}.{kind}[{file_index}]: {path} is "
                            f"declared more than once")
                    paths.add(path)
                    if not isinstance(inventory_path, str):
                        continue
                    if kind == "files" and not under(path, inventory_path):
                        findings.append(
                            f"{set_where}.files[{file_index}]: {path} is "
                            f"outside the inventory")
                    if kind == "external_files":
                        if under(path, inventory_path):
                            findings.append(
                                f"{set_where}.external_files[{file_index}]: "
                                f"{path} is inside the inventory")
                        elif SYSTEMD_UNIT.fullmatch(path) is None:
                            findings.append(
                                f"{set_where}.external_files[{file_index}]: "
                                f"{path} is not an exact "
                                f"/etc/systemd/system/<unit> path")
                        if service:
                            unit = path.rsplit("/", 1)[-1]
                            if unit != service:
                                findings.append(
                                    f"{set_where}: external unit {unit} "
                                    f"disagrees with the package service "
                                    f"{service}")
            for owner in entry.get("owner_data") or []:
                if not isinstance(owner, str):
                    continue
                if isinstance(inventory_path, str) \
                        and not under(owner, inventory_path):
                    findings.append(
                        f"{set_where}: owner_data {owner} is outside the "
                        f"inventory")
                if owner in paths:
                    findings.append(
                        f"{set_where}: {owner} is both a file and owner data")
            link_paths: set[str] = set()
            for link in entry.get("owner_links") or []:
                if not isinstance(link, dict):
                    continue
                path = link.get("path")
                target = link.get("target")
                if not isinstance(path, str) or not isinstance(target, str):
                    continue
                if path in link_paths:
                    findings.append(
                        f"{set_where}: owner link {path} is duplicated")
                link_paths.add(path)
                if path in paths:
                    findings.append(
                        f"{set_where}: {path} is both a file and an owner link")
                if isinstance(inventory_path, str) \
                        and not under(path, inventory_path):
                    findings.append(
                        f"{set_where}: owner link {path} is outside the "
                        f"inventory")
                if target.startswith("/") or ".." in target.split("/"):
                    findings.append(
                        f"{set_where}: owner link {path} target {target!r} must "
                        f"stay inside the inventory")
                elif isinstance(inventory_path, str):
                    resolved = path.rsplit("/", 1)[0] + "/" + target
                    if not under(resolved, inventory_path):
                        findings.append(
                            f"{set_where}: owner link {path} resolves outside "
                            f"the inventory ({resolved})")
        patched: set[str] = set()
        for note, variant in enumerate(package.get("host_variants") or []):
            if not isinstance(variant, dict):
                continue
            digest = variant.get("patched_sha256")
            if digest in patched:
                findings.append(
                    f"{where}.host_variants[{note}]: patched_sha256 "
                    f"{digest[:8] if isinstance(digest, str) else digest}… is "
                    f"mapped more than once")
            patched.add(digest)
            source = variant.get("restore_source")
            if isinstance(source, str) and isinstance(inventory_path, str):
                if not (under(source, inventory_path)
                        or under(source, "/media")):
                    findings.append(
                        f"{where}.host_variants[{note}]: restore_source "
                        f"{source} must live under the inventory or /media")
    return findings


def diff_values(expected: Any, actual: Any, path: str = "$",
                out: list[str] | None = None) -> list[str]:
    """Structural differences between the built and the stored catalog."""
    found = out if out is not None else []
    if len(found) >= MAX_REPORTED_DIFFS:
        return found
    if type(expected) is not type(actual):
        found.append(f"{path}: expected {expected!r}, found {actual!r}")
        return found
    if isinstance(expected, dict):
        for key in sorted(set(expected) | set(actual)):
            if key not in expected:
                found.append(f"{path}: unexpected {key!r}")
            elif key not in actual:
                found.append(f"{path}: missing {key!r}")
            else:
                diff_values(expected[key], actual[key], f"{path}.{key}", found)
    elif isinstance(expected, list):
        if len(expected) != len(actual):
            found.append(
                f"{path}: expected {len(expected)} item(s), found {len(actual)}")
        for index in range(min(len(expected), len(actual))):
            diff_values(expected[index], actual[index], f"{path}[{index}]", found)
    elif expected != actual:
        found.append(f"{path}: expected {expected!r}, found {actual!r}")
    return found


def evidence_findings(document: dict[str, Any], expected: dict[str, Any],
                      withheld: Iterable[dict[str, Any]]) -> list[str]:
    """The emitted catalog must be exactly what the tracked evidence says."""
    findings = diff_values(expected, document)
    documented = {entry["set_id"] for entry in withheld}
    for package in document.get("packages") or []:
        for entry in package.get("sets") or []:
            if isinstance(entry, dict) and entry.get("set_id") in documented:
                findings.append(
                    f"set {entry['set_id']}: withheld by the tracked evidence "
                    f"but present in the catalog")
    return findings


def validate_catalog(document: Any, expected: dict[str, Any],
                     withheld: Iterable[dict[str, Any]], schema: Any) -> list[str]:
    findings = schema_findings(document, schema)
    findings.extend(reject_forbidden_keys(document))
    if not isinstance(document, dict):
        return findings or ["catalog: top level must be an object"]
    findings.extend(cross_field_findings(document))
    findings.extend(evidence_findings(document, expected, withheld))
    return findings


# --- CLI ---------------------------------------------------------------------
def print_report(report: dict[str, Any], path: Path, digest: str) -> None:
    print(f"legacy catalog: {path}")
    print(f"  package {report['package']} — {report['display_name']}")
    probe = report["service_probe"]
    probe_text = "none" if probe is None else ", ".join(
        f"{key}={value}" for key, value in sorted(probe.items()))
    print(f"  inventory {report['inventory_path']}, service "
          f"{report['service'] or '(none)'}, probe {probe_text}")
    for entry in report["sets"]:
        print(f"  set {entry['set_id']} ({entry['capture_status']}): "
              f"{entry['files']} file(s), {entry['external_files']} external "
              f"file(s); set_source {entry['set_source']}")
        for item in entry["a2_excluded"]:
            print(f"    A2 excluded: {item['path']} — {item['reason']}")
    for entry in report["withheld_sets"]:
        print(f"  set {entry['set_id']} ({entry['status']}) withheld: "
              f"{'; '.join(entry['reasons'])}")
    restore = report["restore"]
    print(f"  host variants {report['host_variants']} "
          f"(restore from {restore['host_variants_from']}, "
          f"kinds {', '.join(restore['kinds']) or 'none'}); package restore "
          f"{restore['restore_source']}")
    print(f"  restore note: {restore['note']}")
    if report["capture_pending"]:
        print(f"  capture-pending: {', '.join(report['capture_pending'])} "
              f"(never adopted)")
    print(f"  evidence inventory sha256 {restore['inventory_sha256']}")
    print(f"  catalog sha256 {digest}")


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(
        description="Render or validate the Battery legacy adoption catalog "
                    "(schema 2, offline).")
    parser.add_argument("--inventory", type=Path, default=DEFAULT_INVENTORY)
    parser.add_argument("--priors", type=Path, default=DEFAULT_PRIORS)
    parser.add_argument("--vendor-pins", type=Path, default=DEFAULT_VENDOR_PINS)
    parser.add_argument("--intake", type=Path, default=DEFAULT_INTAKE)
    parser.add_argument("--catalog", type=Path, default=DEFAULT_CATALOG)
    parser.add_argument("--schema", type=Path, default=DEFAULT_SCHEMA)
    parser.add_argument("--restore-sha256", default=None,
                        help="the owner's own backup/latest sha256 when it is "
                             "not a tracked restore candidate")
    parser.add_argument("--restore-source", default=None,
                        help="absolute path of the owner's restore file (under "
                             "the inventory or /media)")
    parser.add_argument("--restore-size", type=int, default=0,
                        help="byte size of the owner's restore file")
    parser.add_argument("--restore-mode", default="0755",
                        help="octal mode of the owner's restore file")
    parser.add_argument("--validate", action="store_true",
                        help="re-read the emitted catalog and print PASS/FAIL")
    parser.add_argument("--json", action="store_true",
                        help="print the report as JSON")
    args = parser.parse_args(argv)

    try:
        evidence = load_evidence(args)
        schema, _ = read_json(args.schema, "contract schema")
    except CatalogError as exc:
        print(f"FAIL: {exc}", file=sys.stderr)
        return 1
    try:
        override = parse_override(args)
    except CatalogError as exc:
        print(f"FAIL: {exc}", file=sys.stderr)
        return 2
    try:
        catalog, report = build_catalog(evidence, override)
    except CatalogError as exc:
        print(f"FAIL: {exc}", file=sys.stderr)
        return 1
    findings = validate_catalog(catalog, catalog, report["withheld_sets"],
                                schema)
    if findings:
        for finding in findings:
            print(f"FAIL: {finding}", file=sys.stderr)
        return 1

    if args.validate:
        try:
            document, _ = read_json(args.catalog, "legacy catalog")
        except CatalogError as exc:
            print(f"FAIL: {exc}", file=sys.stderr)
            return 1
        findings = validate_catalog(document, catalog, report["withheld_sets"],
                                    schema)
        if findings:
            for finding in findings:
                print(f"FAIL: {finding}", file=sys.stderr)
            print(f"FAIL: legacy catalog {args.catalog}", file=sys.stderr)
            return 1
        sets = len(catalog["packages"][0]["sets"])
        pending = report["capture_pending"]
        detail = f": {', '.join(pending)}" if pending else ""
        print(f"PASS: legacy catalog {args.catalog} — schema 2, "
              f"{len(catalog['packages'])} package, {sets} set(s) "
              f"({sets - len(pending)} captured, {len(pending)} "
              f"capture-pending{detail}), "
              f"{report['host_variants']} host variant(s)")
        if args.json:
            print(canonical(report))
        return 0

    payload = canonical(catalog) + "\n"
    try:
        args.catalog.parent.mkdir(parents=True, exist_ok=True)
        args.catalog.write_text(payload, encoding="utf-8")
    except OSError as exc:
        print(f"FAIL: cannot write {args.catalog}: {exc}", file=sys.stderr)
        return 2
    digest = sha256_bytes(payload.encode("utf-8"))
    if args.json:
        print(canonical(report | {"catalog": str(args.catalog),
                                  "catalog_sha256": digest}))
    else:
        print_report(report, args.catalog, digest)
        print(f"PASS: legacy catalog written: {args.catalog}")
    return 0


if __name__ == "__main__":
    try:
        raise SystemExit(main())
    except CatalogError as exc:  # pragma: no cover - defensive
        print(f"FAIL: {exc}", file=sys.stderr)
        raise SystemExit(1)
