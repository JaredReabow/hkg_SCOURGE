#!/usr/bin/env python3
# SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
# SPDX-License-Identifier: AGPL-3.0-only
"""Validate the SCOURGE ``ui.contributions@1`` contract.

This is the executable companion to ``docs/26-ui-contributions.md`` and
``packages/common/ui-contributions.schema.json``. It is deliberately
stdlib-only so hosts, build scripts, the manager and tests can share it.

The package source descriptor is ``ui/contributions.json``. The build embeds
it into the signed manifest (or references it by SHA-256); the signed manifest
is authoritative at runtime. The manager derives the registry from installed
receipts, and the host reads only that manager-derived registry, never a
package file or URL directly. The legacy bridge emits the same shape.

The JSON Schema describes the document shape. This module enforces the
cross-field rules: exact contract and host ABI, host/type capability,
package ownership, duplicate ``(host, id)``, platform-resolved apply
services, page path/hash/generation, ``state_revision`` and the parked gate.

A descriptor never contains an apply URL. ``apply.service`` names a
package-declared loopback service; the platform resolves it to
``http://127.0.0.1:<port>/control/<control>``. Loopback is transport, not
authorization.

The package source is ``ui/contributions.json``; the build embeds it into the
signed manifest (or references it by SHA-256), and the manager derives the
runtime registry from installed receipts. Hosts read that manager-derived
registry, not a package file or URL. The legacy bridge writes the same shape.
"""
from __future__ import annotations

import argparse
import json
import posixpath
import re
import sys
from pathlib import Path
from typing import Any, Iterable, Mapping, Sequence

CONTRACT = "ui.contributions@1"
SCHEMA_VERSION = 1
DESCRIPTOR_SOURCE = "ui/contributions.json"

# v1 control apply is a platform-resolved service mapping. ``config``,
# ``service`` and ``system_change`` are reserved for later platform work and
# are rejected here until the manager defines their authorization and
# transaction rules.
APPLY_KINDS = ("http",)
CONTROL_KINDS = ("toggle", "slider", "select", "timezone", "action")
APPLY_STATUSES = ("applied", "unchanged", "error")

# One canonical host-capability -> registry filename -> sort key mapping.
# The sort key is (host, order, package, id) across hosts; inside one host it
# reduces to (order, package, id).
HOSTS: dict[str, dict[str, Any]] = {
    "tweaks": {
        "capability": "ui.host.tweaks@1",
        "registry": "tweaks.json",
        "types": frozenset({"control"}),
        "kinds": frozenset(CONTROL_KINDS),
        "sort": ("order", "package", "id"),
    },
    "network": {
        "capability": "ui.host.network@1",
        "registry": "network.json",
        "types": frozenset({"page"}),
        "kinds": frozenset(),
        "sort": ("order", "package", "id"),
        "dynamic_pages": False,
    },
}
REGISTRY_SORT = ("host", "order", "package", "id")
NETWORK_DYNAMIC_PAGES_STATUS = "blocked-pending-qt-5.4.1-loader-spike"

ID_RE = re.compile(r"^(?!.*\.\.)[a-z0-9][a-z0-9.-]{0,63}$")
OPTION_ID_RE = re.compile(r"^(?!.*\.\.)[a-z0-9][a-z0-9._-]{0,63}$")
HASH_RE = re.compile(r"^[a-f0-9]{64}$")
GENERATION_RE = re.compile(r"^[A-Za-z0-9][A-Za-z0-9._:-]{0,63}$")
TIMEZONE_RE = re.compile(r"^[A-Za-z0-9][A-Za-z0-9_+\-/]{0,127}$")
OPTIONS_FILE_RE = re.compile(r"^(?!.*\.\.)(?!/)[A-Za-z0-9._/-]+\.json$")
IMPORT_PATH_RE = re.compile(r"^scourge-packages/(?!.*\.\.)[a-z0-9][a-z0-9.-]{0,63}/[A-Za-z0-9._/-]+\.(qml|js)$")

MAX_CONTROLS = 64
MAX_PAGES = 1
MAX_TITLE = 120
MAX_DESCRIPTION = 500
MAX_GROUP = 80

_MISSING = object()

CONTROL_COMMON_FIELDS = {
    "id",
    "kind",
    "title",
    "description",
    "group",
    "order",
    "allow_driving",
    "apply",
}
KIND_FIELDS = {
    "toggle": {"default"},
    "slider": {"min", "max", "step", "base", "unit", "default"},
    "select": {"options", "default"},
    "timezone": {"default", "options_file", "options_sha256"},
    "action": {"confirm", "danger"},
}
PAGE_FIELDS = {
    "id",
    "type",
    "title",
    "description",
    "order",
    "path",
    "sha256",
    "generation",
    "imports",
}
IMPORT_FIELDS = {"path", "sha256"}
OWNER_FIELDS = {"package", "manifest_sha256", "generation"}
TOMBSTONE_FIELDS = {"host", "id", "prior_package", "prior_generation", "reason"}
TOMBSTONE_REASONS = ("removed", "transferred")
# A retired ownership is part of the generation it disappeared in and the one
# after it; at the next generation the id is unknown again.
TOMBSTONE_GENERATIONS = 2
DESCRIPTOR_FIELDS = {
    "schema",
    "contract",
    "host",
    "host_abi",
    "package",
    "type",
    "description",
}
CONTROL_DESCRIPTOR_FIELDS = DESCRIPTOR_FIELDS | {"controls"}
PAGE_DESCRIPTOR_FIELDS = DESCRIPTOR_FIELDS | {"contributions"}


def _is_int(value: object) -> bool:
    return isinstance(value, int) and not isinstance(value, bool)


def _is_text(value: object) -> bool:
    return isinstance(value, str)


def _add(errors: list[str], where: str, message: str) -> None:
    errors.append(f"{where}: {message}")


def _valid_id(value: object) -> bool:
    return _is_text(value) and bool(ID_RE.fullmatch(value))


def _valid_option_id(value: object) -> bool:
    return _is_text(value) and bool(OPTION_ID_RE.fullmatch(value))


def _valid_hash(value: object) -> bool:
    return _is_text(value) and bool(HASH_RE.fullmatch(value))


def _valid_generation(value: object) -> bool:
    return _is_text(value) and bool(GENERATION_RE.fullmatch(value))


def _valid_timezone(value: object) -> bool:
    if not _is_text(value) or not TIMEZONE_RE.fullmatch(value):
        return False
    return ".." not in value and not value.startswith("/")


def _timezone_catalog(values: Iterable[str] | None) -> set[str] | None:
    if values is None or isinstance(values, (str, bytes)):
        return None
    return {value for value in values if _is_text(value)}


def _collection_set(
    value: object,
    label: str,
    errors: list[str],
    where: str = "input",
) -> set[str] | None:
    """Normalize an install-state collection; never iterate a bare string."""
    if value is None:
        return None
    if isinstance(value, (str, bytes)):
        _add(errors, where, f"{label} must be a collection of ids, not a string")
        return None
    try:
        items = set(value)  # type: ignore[arg-type]
    except TypeError:
        _add(errors, where, f"{label} must be an iterable")
        return None
    if not all(_is_text(item) for item in items):
        _add(errors, where, f"{label} entries must be strings")
        return None
    return items


def _port_set(value: object) -> set[int] | None:
    if _is_int(value):
        return {int(value)}
    if isinstance(value, (set, frozenset, list, tuple)):
        ports: set[int] = set()
        for item in value:
            if not _is_int(item):
                return None
            ports.add(int(item))
        return ports
    return None


def registry_filename(host: str) -> str:
    """Return the one canonical registry filename for a host."""
    if not _is_text(host) or host not in HOSTS:
        raise ValueError(f"unknown host {host!r}")
    return HOSTS[host]["registry"]


def sort_key(host: str, entry: Mapping[str, Any]) -> tuple[str, int, str, str]:
    """Canonical registry order across hosts: (host, order, package, id)."""
    order = entry.get("order")
    if not _is_int(order):
        order = 0
    package = entry.get("package")
    if not _is_text(package):
        package = ""
    contribution_id = entry.get("id")
    if not _is_text(contribution_id):
        contribution_id = ""
    return (host, int(order), package, contribution_id)


def _generation_of(state_revision: object) -> int | None:
    """The numeric registry generation, when ``state_revision`` is one."""
    if _is_text(state_revision) and state_revision.isdigit():
        return int(state_revision)
    return None


def _validate_owner(
    owner: object,
    package: str | None,
    generation: int | None,
    errors: list[str],
) -> None:
    """Validate a manager-derived ``owner`` block (docs/26 §3.1).

    ``owner`` is derived from the installed receipt, never from a manifest, and
    the legacy lane may omit it. When it is present every field is checked, and
    its generation must agree with the document's ``state_revision``.
    """
    where = "descriptor.owner"
    if not isinstance(owner, dict):
        _add(errors, where, "owner must be an object")
        return
    unknown = sorted(set(owner) - OWNER_FIELDS)
    if unknown:
        _add(errors, where, f"unknown field(s): {', '.join(unknown)}")
    missing = sorted(OWNER_FIELDS - set(owner))
    if missing:
        _add(errors, where, f"missing field(s): {', '.join(missing)}")
    owner_package = owner.get("package")
    if not _valid_id(owner_package):
        _add(errors, where, f"invalid package {owner_package!r}")
    elif package is not None and owner_package != package:
        _add(
            errors,
            where,
            f"package {owner_package!r} is not the descriptor's package {package!r}",
        )
    manifest_sha256 = owner.get("manifest_sha256")
    if not _is_text(manifest_sha256) or (
        manifest_sha256 and not HASH_RE.match(manifest_sha256)
    ):
        _add(
            errors,
            where,
            "manifest_sha256 must be a lowercase sha256 or empty for a legacy receipt",
        )
    owner_generation = owner.get("generation")
    if not _is_int(owner_generation) or owner_generation < 0:
        _add(errors, where, "generation must be a non-negative integer")
    elif generation is not None and owner_generation != generation:
        _add(
            errors,
            where,
            f"generation {owner_generation} does not match state_revision {generation}",
        )


def _validate_tombstones(
    tombstones: object,
    *,
    host: str,
    state_revision: object,
    live: set[tuple[str, str]],
    errors: list[str],
) -> None:
    """Validate retired ownerships (docs/26 §3.2).

    ``live`` is the set of ``(id, package)`` a descriptor in this document
    currently owns. A live entry may be tombstoned for a *different* package (a
    transfer) but never for the package that owns it now, and a tombstone past
    its retention window is stale output, not history.
    """
    if not isinstance(tombstones, list):
        _add(errors, "registry document", "tombstones must be a list")
        return
    generation = _generation_of(state_revision)
    seen: set[tuple[str, str]] = set()
    for index, tombstone in enumerate(tombstones):
        where = f"tombstones[{index}]"
        if not isinstance(tombstone, dict):
            _add(errors, where, "tombstone must be an object")
            continue
        unknown = sorted(set(tombstone) - TOMBSTONE_FIELDS)
        if unknown:
            _add(errors, where, f"unknown field(s): {', '.join(unknown)}")
        missing = sorted(TOMBSTONE_FIELDS - set(tombstone))
        if missing:
            _add(errors, where, f"missing field(s): {', '.join(missing)}")
        if tombstone.get("host") != host:
            _add(errors, where, "host does not match the requested host")
        entry_id = tombstone.get("id")
        if not _valid_id(entry_id):
            _add(errors, where, f"invalid id {entry_id!r}")
            entry_id = None
        prior_package = tombstone.get("prior_package")
        if not _valid_id(prior_package):
            _add(errors, where, f"invalid prior_package {prior_package!r}")
            prior_package = None
        prior_generation = tombstone.get("prior_generation")
        if not _is_int(prior_generation) or prior_generation < 0:
            _add(errors, where, "prior_generation must be a non-negative integer")
            prior_generation = None
        if tombstone.get("reason") not in TOMBSTONE_REASONS:
            _add(
                errors,
                where,
                f"reason must be one of {', '.join(TOMBSTONE_REASONS)}",
            )
        if entry_id is not None and prior_package is not None:
            if (entry_id, prior_package) in seen:
                _add(
                    errors,
                    where,
                    f"duplicate tombstone ({host}, {entry_id!r}) for {prior_package!r}",
                )
            seen.add((entry_id, prior_package))
            if (entry_id, prior_package) in live:
                _add(
                    errors,
                    where,
                    f"({host}, {entry_id!r}) is live for {prior_package!r} and tombstoned",
                )
        if prior_generation is not None and generation is not None:
            if prior_generation + TOMBSTONE_GENERATIONS < generation:
                _add(
                    errors,
                    where,
                    f"tombstone for {entry_id!r} expired at generation {generation}",
                )


def _validate_apply_mapping(
    apply: object,
    package: str,
    service_grants: Mapping[str, Iterable[str]] | None,
    installed_packages: Iterable[str] | None,
    package_ports: Mapping[str, int] | None,
    where: str,
) -> list[str]:
    errors: list[str] = []
    if not isinstance(apply, dict):
        _add(errors, where, "apply must be an object")
        return errors
    unknown = sorted(set(apply) - {"kind", "service"})
    if unknown:
        _add(errors, where, f"unknown apply field(s): {', '.join(unknown)}")
    if apply.get("kind") not in APPLY_KINDS:
        _add(errors, where, f"unsupported apply kind {apply.get('kind')!r}")
    service = apply.get("service")
    if not _valid_id(service):
        _add(errors, where, f"invalid apply.service {service!r}")
        service = None
    if service is not None:
        if service_grants is not None:
            allowed = service_grants.get(package)
            if allowed is None or service not in set(allowed):
                _add(errors, where, f"apply.service {service!r} is not granted to {package!r}")
        if installed_packages is not None and service not in set(installed_packages):
            _add(errors, where, f"apply.service {service!r} is not installed")
    if package_ports is not None and service is not None:
        port = package_ports.get(service)
        if not _is_int(port) or not 1 <= port <= 65535:
            _add(
                errors,
                where,
                f"apply.service {service!r} declares no valid HTTP port",
            )
    return errors


def resolve_apply_url(
    control_id: str,
    apply: Mapping[str, Any],
    package_ports: Mapping[str, int],
) -> str:
    """Resolve a descriptor service mapping to the platform-owned URL.

    This is the only place an apply URL exists. The descriptor cannot supply a
    host, port, scheme, path, query, fragment or redirect. The platform maps
    the service to its declared loopback port and ``/control/<id>``.
    """
    if not _valid_id(control_id):
        raise ValueError(f"invalid control id {control_id!r}")
    errors = _validate_apply_mapping(apply, "", None, None, package_ports, "apply")
    if errors:
        raise ValueError("; ".join(errors))
    service = apply["service"]
    port = package_ports[service]
    return f"http://127.0.0.1:{port}/control/{control_id}"


def _check_text(
    value: object,
    where: str,
    errors: list[str],
    *,
    required: bool = False,
    maximum: int = MAX_DESCRIPTION,
    label: str = "value",
) -> None:
    if value is _MISSING:
        if required:
            _add(errors, where, f"{label} is required and must be a string")
        return
    if not _is_text(value):
        _add(errors, where, f"{label} must be a string")
        return
    if required and not value.strip():
        _add(errors, where, f"{label} must not be empty")
    if len(value) > maximum:
        _add(errors, where, f"{label} is longer than {maximum} characters")


def _validate_control(
    control: object,
    package: str,
    installed_packages: Iterable[str] | None,
    package_ports: Mapping[str, int] | None,
    package_files: Mapping[str, Mapping[str, str]] | None,
    service_grants: Mapping[str, Iterable[str]] | None,
    timezone_catalog: set[str] | None,
    errors: list[str],
    where: str,
) -> str | None:
    if not isinstance(control, dict):
        _add(errors, where, "control must be an object")
        return None

    kind = control.get("kind")
    if kind not in CONTROL_KINDS:
        _add(errors, where, f"unknown control kind {kind!r}")
        return None

    allowed = CONTROL_COMMON_FIELDS | KIND_FIELDS[kind]
    unknown = sorted(set(control) - allowed)
    if unknown:
        _add(errors, where, f"unknown field(s) for {kind}: {', '.join(unknown)}")

    control_id = control.get("id")
    if not _valid_id(control_id):
        _add(errors, where, f"invalid control id {control_id!r}")
        control_id = None

    _check_text(
        control.get("title", _MISSING), where, errors, required=True, maximum=MAX_TITLE,
        label="title",
    )
    _check_text(
        control.get("description", _MISSING), where, errors, maximum=MAX_DESCRIPTION,
        label="description",
    )
    _check_text(
        control.get("group", _MISSING), where, errors, maximum=MAX_GROUP, label="group",
    )

    order = control.get("order")
    if not _is_int(order) or not 0 <= order <= 10000:
        _add(errors, where, "order must be an integer in 0..10000")

    allow_driving = control.get("allow_driving", False)
    if not isinstance(allow_driving, bool):
        _add(errors, where, "allow_driving must be a boolean")

    errors.extend(
        _validate_apply_mapping(
            control.get("apply"), package, service_grants, installed_packages,
            package_ports, f"{where}.apply",
        )
    )

    if kind == "toggle":
        if not isinstance(control.get("default"), bool):
            _add(errors, where, "toggle default must be a boolean")

    elif kind == "slider":
        minimum = control.get("min")
        maximum = control.get("max")
        step = control.get("step")
        base = control.get("base")
        default = control.get("default")
        unit = control.get("unit")
        for field, value in (
            ("min", minimum),
            ("max", maximum),
            ("step", step),
            ("base", base),
            ("default", default),
        ):
            if not _is_int(value):
                _add(errors, where, f"slider {field} must be an integer")
        if _is_int(step) and step <= 0:
            _add(errors, where, "slider step must be a positive integer")
        if _is_int(minimum) and _is_int(maximum) and minimum > maximum:
            _add(errors, where, "slider min must not exceed max")
        if _is_int(minimum) and _is_int(maximum) and _is_int(base):
            if not minimum <= base <= maximum:
                _add(errors, where, "slider base must be inside min..max")
        if _is_int(minimum) and _is_int(maximum) and _is_int(default):
            if not minimum <= default <= maximum:
                _add(errors, where, "slider default must be inside min..max")
        if _is_int(base) and _is_int(step) and step > 0 and _is_int(default):
            if (default - base) % step != 0:
                _add(errors, where, "slider default must align to base + n*step")
        _check_text(control.get("unit", _MISSING), where, errors, required=True, maximum=16, label="unit")
        if control_id == "disclaimer.timeout":
            if not _is_int(minimum) or minimum != 1000:
                _add(errors, where, "disclaimer.timeout min must be 1000")
            if not _is_int(maximum) or maximum != 10000:
                _add(errors, where, "disclaimer.timeout max must be 10000")
            if not _is_int(step) or step != 250:
                _add(errors, where, "disclaimer.timeout step must be 250")
            if not _is_int(base) or base != 1000:
                _add(errors, where, "disclaimer.timeout base must be 1000")
            if control.get("unit") != "ms":
                _add(errors, where, "disclaimer.timeout unit must be ms")
            if _is_int(default) and default != 2000:
                _add(errors, where, "disclaimer.timeout default must be 2000")

    elif kind == "select":
        options = control.get("options")
        default = control.get("default")
        if not isinstance(options, list) or not 1 <= len(options) <= 256:
            _add(errors, where, "select options must be a list of 1..256 entries")
        else:
            seen: set[str] = set()
            for index, option in enumerate(options):
                opt_where = f"{where}.options[{index}]"
                if not isinstance(option, dict):
                    _add(errors, opt_where, "option must be an object")
                    continue
                unknown_option = sorted(set(option) - {"id", "label"})
                if unknown_option:
                    _add(
                        errors,
                        opt_where,
                        f"unknown option field(s): {', '.join(unknown_option)}",
                    )
                option_id = option.get("id")
                label = option.get("label")
                if not _valid_option_id(option_id):
                    _add(errors, opt_where, "option id must be a stable identifier")
                elif option_id in seen:
                    _add(errors, opt_where, f"duplicate option id {option_id!r}")
                else:
                    seen.add(option_id)
                _check_text(
                    option.get("label", _MISSING), opt_where, errors, required=True, maximum=80,
                    label="option label",
                )
            if not _is_text(default) or default not in seen:
                _add(errors, where, "select default must match one option id")

    elif kind == "timezone":
        default = control.get("default")
        if not _valid_timezone(default):
            _add(errors, where, "timezone default must be a safe IANA name")
        elif timezone_catalog is None:
            _add(
                errors,
                where,
                "timezone controls require the installed IANA catalog",
            )
        elif default not in timezone_catalog:
            _add(errors, where, f"timezone {default!r} is not in the installed catalog")
        options_file = control.get("options_file")
        options_ok = _is_text(options_file) and bool(OPTIONS_FILE_RE.fullmatch(options_file))
        if not options_ok:
            _add(errors, where, "timezone options_file must be a package-relative .json path")
        if not _valid_hash(control.get("options_sha256")):
            _add(errors, where, "timezone options_sha256 must be 64 lowercase hex characters")
        if options_ok and package_files is not None and package is not None:
            files = package_files.get(package)
            expected = control.get("options_sha256")
            if not isinstance(files, Mapping):
                _add(errors, where, f"package {package!r} has no file receipt")
            elif options_file not in files:
                _add(errors, where, f"options_file {options_file!r} is not in the package receipt")
            elif files[options_file] != expected:
                _add(errors, where, "options_file sha256 does not match the package receipt")
        elif options_ok and package_files is None:
            _add(errors, where, "package_files is required to verify options_file")

    elif kind == "action":
        _check_text(
            control.get("confirm", _MISSING), where, errors, required=True, maximum=240,
            label="confirm",
        )
        danger = control.get("danger", False)
        if not isinstance(danger, bool):
            _add(errors, where, "action danger must be a boolean")

    return control_id


def _validate_page(
    page: object,
    package: str,
    package_files: Mapping[str, Mapping[str, str]] | None,
    errors: list[str],
    where: str,
) -> str | None:
    if not isinstance(page, dict):
        _add(errors, where, "page contribution must be an object")
        return None
    unknown = sorted(set(page) - PAGE_FIELDS)
    if unknown:
        _add(errors, where, f"unknown page field(s): {', '.join(unknown)}")

    page_id = page.get("id")
    if not _valid_id(page_id):
        _add(errors, where, f"invalid page id {page_id!r}")
        page_id = None
    if page.get("type") != "page":
        _add(errors, where, "page contribution type must be 'page'")
    _check_text(
        page.get("title", _MISSING), where, errors, required=True, maximum=MAX_TITLE,
        label="title",
    )
    _check_text(
        page.get("description", _MISSING), where, errors, maximum=MAX_DESCRIPTION,
        label="description",
    )
    order = page.get("order")
    if not _is_int(order) or not 0 <= order <= 10000:
        _add(errors, where, "order must be an integer in 0..10000")

    expected_path = f"scourge-packages/{package}/Page.qml"
    if page.get("path") != expected_path:
        _add(errors, where, f"path must be exactly {expected_path!r}")
    if not _valid_hash(page.get("sha256")):
        _add(errors, where, "sha256 must be 64 lowercase hex characters")
    if not _valid_generation(page.get("generation")):
        _add(errors, where, "generation must be a safe non-empty identifier")

    files = package_files.get(package) if package_files is not None else None
    if package_files is None:
        _add(errors, where, "package_files is required to verify the page receipt")
    elif not isinstance(files, Mapping):
        _add(errors, where, f"package {package!r} has no file receipt")
    else:
        if expected_path not in files:
            _add(errors, where, "Page.qml is not in the package receipt")
        elif files[expected_path] != page.get("sha256"):
            _add(errors, where, "Page.qml sha256 does not match the package receipt")

    imports = page.get("imports", [])
    if not isinstance(imports, list) or len(imports) > 64:
        _add(errors, where, "imports must be a list of at most 64 entries")
    else:
        prefix = f"scourge-packages/{package}/"
        seen_imports: set[str] = set()
        for index, entry in enumerate(imports):
            imp_where = f"{where}.imports[{index}]"
            if not isinstance(entry, dict):
                _add(errors, imp_where, "import must be an object")
                continue
            unknown_import = sorted(set(entry) - IMPORT_FIELDS)
            if unknown_import:
                _add(
                    errors,
                    imp_where,
                    f"unknown import field(s): {', '.join(unknown_import)}",
                )
            path = entry.get("path")
            if (
                not _is_text(path)
                or not IMPORT_PATH_RE.fullmatch(path)
                or not path.startswith(prefix)
            ):
                _add(
                    errors,
                    imp_where,
                    f"import path must be package-owned .qml/.js under {prefix!r}",
                )
            if _is_text(path):
                normalized = posixpath.normpath(path)
                if normalized in seen_imports:
                    _add(errors, imp_where, f"duplicate import path {path!r}")
                if normalized == expected_path:
                    _add(errors, imp_where, "page must not import itself")
                seen_imports.add(normalized)
                if isinstance(files, Mapping):
                    if path not in files:
                        _add(errors, imp_where, "import is not in the package receipt")
                    elif files[path] != entry.get("sha256"):
                        _add(errors, imp_where, "import sha256 does not match the package receipt")
            if not _valid_hash(entry.get("sha256")):
                _add(errors, imp_where, "import sha256 must be 64 lowercase hex characters")
    return page_id


def validate_descriptor(
    document: object,
    *,
    expected_host: str | None = None,
    package_ports: Mapping[str, int] | None = None,
    package_files: Mapping[str, Mapping[str, str]] | None = None,
    service_grants: Mapping[str, Iterable[str]] | None = None,
    timezone_catalog: Iterable[str] | None = None,
    installed_packages: Iterable[str] | None = None,
    available_hosts: Iterable[str] | None = None,
    registry: bool = False,
    generation: int | None = None,
) -> list[str]:
    """Return a list of contract violations; an empty list means valid.

    ``package_ports`` is the manager's service-package -> declared HTTP port
    map. When supplied, every apply service must declare a valid port. The
    manager must supply it; a standalone descriptor check may omit it.

    ``timezone_catalog`` is the installed IANA zone list. It is required for
    any descriptor containing a ``timezone`` control; a timezone not in the
    installed catalog is rejected.

    ``installed_packages`` and ``available_hosts`` are optional install-state
    checks for the manager/legacy host.

    ``registry`` accepts the manager-derived ``owner`` block a published
    registry entry carries and validates it (docs/26 §3.1); a package manifest
    still rejects it. ``generation`` is the document's committed generation,
    when it has a numeric one.
    """
    errors: list[str] = []
    if not isinstance(document, dict):
        return ["descriptor: must be a JSON object"]

    installed = _collection_set(installed_packages, "installed_packages", errors, "descriptor")
    available = _collection_set(available_hosts, "available_hosts", errors, "descriptor")
    if timezone_catalog is not None and _timezone_catalog(timezone_catalog) is None:
        _add(errors, "descriptor", "timezone_catalog must be a collection of IANA names")

    schema = document.get("schema")
    if not _is_int(schema) or schema != SCHEMA_VERSION:
        _add(errors, "descriptor", f"schema must be {SCHEMA_VERSION}")

    if document.get("contract") != CONTRACT:
        _add(errors, "descriptor", f"contract must be {CONTRACT!r}")

    host = document.get("host")
    if not _is_text(host) or host not in HOSTS:
        _add(errors, "descriptor", f"unknown host {host!r}")
        return errors
    if expected_host is not None and host != expected_host:
        _add(errors, "descriptor", f"host {host!r} does not match {expected_host!r}")

    host_spec = HOSTS[host]
    if document.get("host_abi") != host_spec["capability"]:
        _add(
            errors,
            "descriptor",
            f"host_abi must be the exact supported ABI {host_spec['capability']!r}",
        )

    package = document.get("package")
    if not _valid_id(package):
        _add(errors, "descriptor", f"invalid package id {package!r}")
        package = None
    elif installed is not None and package not in installed:
        _add(errors, "descriptor", f"package {package!r} is not installed")
    if available is not None and host not in available:
        _add(errors, "descriptor", f"host capability {host!r} is not installed")

    doc_type = document.get("type")
    if not _is_text(doc_type) or doc_type not in host_spec["types"]:
        accepted = ", ".join(sorted(host_spec["types"]))
        _add(
            errors,
            "descriptor",
            f"host {host!r} accepts {accepted} contributions, not {doc_type!r}",
        )

    expected_fields = set(
        CONTROL_DESCRIPTOR_FIELDS if doc_type == "control" else PAGE_DESCRIPTOR_FIELDS
    )
    if registry:
        expected_fields.add("owner")
    unknown = sorted(set(document) - expected_fields)
    if unknown:
        _add(errors, "descriptor", f"unknown field(s): {', '.join(unknown)}")
    if registry and "owner" in document:
        _validate_owner(document["owner"], package, generation, errors)

    _check_text(
        document.get("description", _MISSING), "descriptor", errors,
        maximum=MAX_DESCRIPTION, label="description",
    )

    catalog = _timezone_catalog(timezone_catalog)

    if doc_type == "control":
        if "contributions" in document:
            _add(errors, "descriptor", "control descriptor must not contain contributions")
        controls = document.get("controls")
        if not isinstance(controls, list) or not controls:
            _add(errors, "descriptor", "controls must be a non-empty list")
            return errors
        if len(controls) > MAX_CONTROLS:
            _add(errors, "descriptor", f"controls exceeds {MAX_CONTROLS} entries")
        seen: dict[str, int] = {}
        for index, control in enumerate(controls):
            where = f"controls[{index}]"
            control_id = _validate_control(
                control, package or "", installed, package_ports, package_files,
                service_grants, catalog, errors, where,
            )
            if control_id is None:
                continue
            if control_id in seen:
                _add(
                    errors,
                    where,
                    f"duplicate control id {control_id!r} "
                    f"(first at controls[{seen[control_id]}])",
                )
            else:
                seen[control_id] = index

    elif doc_type == "page":
        if "controls" in document:
            _add(errors, "descriptor", "page descriptor must not contain controls")
        contributions = document.get("contributions")
        if not isinstance(contributions, list) or not contributions:
            _add(errors, "descriptor", "contributions must be a non-empty list")
            return errors
        if len(contributions) > MAX_PAGES:
            _add(errors, "descriptor", f"contributions exceeds {MAX_PAGES} entries")
        seen = {}
        for index, page in enumerate(contributions):
            where = f"contributions[{index}]"
            page_id = _validate_page(page, package or "", package_files, errors, where)
            if page_id is None:
                continue
            if page_id in seen:
                _add(
                    errors,
                    where,
                    f"duplicate page id {page_id!r} "
                    f"(first at contributions[{seen[page_id]}])",
                )
            else:
                seen[page_id] = index

    return errors


def _descriptor_ids(document: object) -> list[tuple[str, str, str]]:
    """Return (host, id, package) for controls and pages in one descriptor."""
    if not isinstance(document, dict):
        return []
    host = document.get("host")
    package = document.get("package")
    if not _is_text(host) or not _is_text(package):
        return []
    pairs: list[tuple[str, str, str]] = []
    for key in ("controls", "contributions"):
        entries = document.get(key)
        if not isinstance(entries, list):
            continue
        for entry in entries:
            if isinstance(entry, dict) and _is_text(entry.get("id")):
                pairs.append((host, entry["id"], package))
    return pairs


def validate_registry(
    descriptors: Sequence[object],
    *,
    host: str,
    package_ports: Mapping[str, int] | None = None,
    package_files: Mapping[str, Mapping[str, str]] | None = None,
    service_grants: Mapping[str, Iterable[str]] | None = None,
    timezone_catalog: Iterable[str] | None = None,
    installed_packages: Iterable[str] | None = None,
    available_hosts: Iterable[str] | None = None,
    state_revision: object = _MISSING,
) -> list[str]:
    """Validate a host's merged registry view and block duplicate (host,id).

    Uniqueness is over ``(host, id)`` across both control and page
    contributions, not just within one contribution array. ``state_revision``
    is required: a registry without one cannot support stale-write detection.
    """
    errors: list[str] = []
    if not _is_text(host) or host not in HOSTS:
        return [f"registry: unknown host {host!r}"]
    if not isinstance(descriptors, Sequence) or isinstance(descriptors, (str, bytes)):
        return ["registry: descriptors must be a list"]

    seen: dict[tuple[str, str], str] = {}
    page_packages: set[str] = set()
    for index, document in enumerate(descriptors):
        where = f"descriptors[{index}]"
        for error in validate_descriptor(
            document,
            expected_host=host,
            package_ports=package_ports,
            package_files=package_files,
            service_grants=service_grants,
            timezone_catalog=timezone_catalog,
            installed_packages=installed_packages,
            available_hosts=available_hosts,
            registry=True,
            generation=_generation_of(state_revision),
        ):
            errors.append(f"{where}: {error}")
        if isinstance(document, dict) and document.get("host") == "network":
            package = document.get("package")
            contributions = document.get("contributions")
            if _is_text(package) and isinstance(contributions, list):
                if package in page_packages or len(contributions) > 1:
                    _add(errors, where, f"package {package!r} has more than one page")
                page_packages.add(package)
        for entry_host, contribution_id, package in _descriptor_ids(document):
            key = (entry_host, contribution_id)
            owner = seen.get(key)
            if owner is not None:
                _add(
                    errors,
                    where,
                    f"duplicate ({entry_host}, {contribution_id!r}) "
                    f"already declared by {owner!r}",
                )
            else:
                seen[key] = package

    if state_revision is _MISSING:
        _add(errors, "registry", "state_revision is required")
    elif (
        not _is_text(state_revision)
        or not state_revision.strip()
        or len(state_revision) > 128
    ):
        _add(errors, "registry", "state_revision must be a non-empty opaque string")
    return errors


def validate_registry_document(
    document: object,
    *,
    host: str,
    package_ports: Mapping[str, int] | None = None,
    package_files: Mapping[str, Mapping[str, str]] | None = None,
    service_grants: Mapping[str, Iterable[str]] | None = None,
    timezone_catalog: Iterable[str] | None = None,
    installed_packages: Iterable[str] | None = None,
    available_hosts: Iterable[str] | None = None,
) -> list[str]:
    """Validate the serialized registry file a host reads."""
    errors: list[str] = []
    if not isinstance(document, dict):
        return ["registry document: must be a JSON object"]
    allowed = {
        "contract",
        "schema",
        "host",
        "state_revision",
        "descriptors",
        "tombstones",
    }
    unknown = sorted(set(document) - allowed)
    if unknown:
        _add(errors, "registry document", f"unknown field(s): {', '.join(unknown)}")
    if document.get("contract") != CONTRACT:
        _add(errors, "registry document", f"contract must be {CONTRACT!r}")
    if not _is_int(document.get("schema")) or document.get("schema") != SCHEMA_VERSION:
        _add(errors, "registry document", f"schema must be {SCHEMA_VERSION}")
    if document.get("host") != host:
        _add(errors, "registry document", "host does not match the requested host")
    descriptors = document.get("descriptors")
    if not isinstance(descriptors, list):
        _add(errors, "registry document", "descriptors must be a list")
        return errors
    errors.extend(
        validate_registry(
            descriptors,
            host=host,
            package_ports=package_ports,
            package_files=package_files,
            service_grants=service_grants,
            timezone_catalog=timezone_catalog,
            installed_packages=installed_packages,
            available_hosts=available_hosts,
            state_revision=document.get("state_revision", _MISSING),
        )
    )
    entries: list[tuple[tuple[str, int, str, str], str]] = []
    live: set[tuple[str, str]] = set()
    for index, descriptor in enumerate(descriptors):
        if not isinstance(descriptor, dict):
            continue
        package = descriptor.get("package")
        if not _is_text(package):
            package = ""
        for key in ("controls", "contributions"):
            items = descriptor.get(key)
            if not isinstance(items, list):
                continue
            for item in items:
                if isinstance(item, dict):
                    contribution_id = item.get("id")
                    if _is_text(contribution_id):
                        live.add((contribution_id, package))
                    entries.append((sort_key(host, {**item, "package": package}), f"descriptors[{index}]"))
    if [key for key, _ in entries] != sorted(key for key, _ in entries):
        _add(errors, "registry document", "entries are not in canonical sort order")
    if "tombstones" in document:
        _validate_tombstones(
            document["tombstones"],
            host=host,
            state_revision=document.get("state_revision", _MISSING),
            live=live,
            errors=errors,
        )
    return errors


def validate_apply_request(
    request: object,
    *,
    host: str,
    control_id: str | None = None,
) -> list[str]:
    """Validate the wire body for POST /ui/contributions/<id>."""
    errors: list[str] = []
    if not isinstance(request, dict):
        return ["apply request: must be a JSON object"]
    if host != "tweaks":
        _add(errors, "apply request", "v1 apply requests are tweaks controls only")
    if control_id is not None and not _valid_id(control_id):
        _add(errors, "apply request", f"invalid route control id {control_id!r}")
    allowed = {"host", "state_revision", "value", "run"}
    unknown = sorted(set(request) - allowed)
    if unknown:
        _add(errors, "apply request", f"unknown field(s): {', '.join(unknown)}")
    if request.get("host") != host:
        _add(errors, "apply request", "host is missing or does not match")
    revision = request.get("state_revision")
    if not _is_text(revision) or not revision.strip() or len(revision) > 128:
        _add(errors, "apply request", "state_revision must be a non-empty opaque string")
    has_value = "value" in request
    has_run = "run" in request
    if has_value == has_run:
        _add(errors, "apply request", "exactly one of value or run is required")
    if has_run and not isinstance(request.get("run"), bool):
        _add(errors, "apply request", "run must be a boolean")
    return errors


def _control_by_id(document: Mapping[str, Any], control_id: str) -> Mapping[str, Any] | None:
    controls = document.get("controls")
    if not isinstance(controls, list):
        return None
    matches = [
        control
        for control in controls
        if isinstance(control, dict) and control.get("id") == control_id
    ]
    return matches[0] if len(matches) == 1 else None


def _validate_control_value(
    control: Mapping[str, Any],
    value: object,
    timezone_catalog: set[str] | None,
    errors: list[str],
    where: str,
) -> None:
    kind = control.get("kind")
    if kind == "action":
        if value is not _MISSING:
            _add(errors, where, "action must not carry a value")
        return
    if value is _MISSING:
        _add(errors, where, "value is required")
        return

    if kind == "toggle":
        if not isinstance(value, bool):
            _add(errors, where, "toggle value must be a boolean")
    elif kind == "slider":
        if not _is_int(value):
            _add(errors, where, "slider value must be an integer")
        else:
            minimum = control.get("min")
            maximum = control.get("max")
            step = control.get("step")
            base = control.get("base")
            if _is_int(minimum) and _is_int(maximum):
                if not minimum <= value <= maximum:
                    _add(errors, where, "slider value is outside min..max")
            if _is_int(base) and _is_int(step) and step > 0:
                if (value - base) % step != 0:
                    _add(errors, where, "slider value does not align to base + n*step")
    elif kind == "select":
        options = control.get("options")
        ids = {
            option.get("id")
            for option in options
            if isinstance(option, dict) and _is_text(option.get("id"))
        } if isinstance(options, list) else set()
        if not _is_text(value) or value not in ids:
            _add(errors, where, "select value is not one of the declared option ids")
    elif kind == "timezone":
        if not _valid_timezone(value):
            _add(errors, where, "timezone value must be a safe IANA name")
        elif timezone_catalog is None:
            _add(errors, where, "timezone apply requires the installed IANA catalog")
        elif value not in timezone_catalog:
            _add(errors, where, f"timezone {value!r} is not in the installed catalog")


def validate_apply(
    document: object,
    control_id: str,
    *,
    host: str,
    state_revision: object,
    current_state_revision: object,
    vehicle_state: str | None,
    value: object = _MISSING,
    run: bool = False,
    package_ports: Mapping[str, int] | None = None,
    package_files: Mapping[str, Mapping[str, str]] | None = None,
    service_grants: Mapping[str, Iterable[str]] | None = None,
    timezone_catalog: Iterable[str] | None = None,
    installed_packages: Iterable[str] | None = None,
    available_hosts: Iterable[str] | None = None,
) -> list[str]:
    """Validate one apply request, including revision and parked gate."""
    errors: list[str] = []
    if not isinstance(document, dict):
        return ["descriptor: must be a JSON object"]
    if not _is_text(host) or host not in HOSTS:
        return [f"apply: unknown host {host!r}"]
    if document.get("host") != host:
        return [f"apply: request host {host!r} does not match descriptor host"]
    if host != "tweaks" or document.get("type") != "control":
        return ["apply: only tweaks control descriptors are applyable in v1"]

    if run and value is not _MISSING:
        _add(errors, "apply", "value and run are mutually exclusive")
    catalog = _timezone_catalog(timezone_catalog)
    installed = _collection_set(installed_packages, "installed_packages", errors, "apply")
    available = _collection_set(available_hosts, "available_hosts", errors, "apply")
    if not package_ports:
        _add(errors, "apply", "package_ports is required to resolve the apply service")
    if installed_packages is None:
        _add(errors, "apply", "installed_packages is required for apply ownership")
    if available_hosts is None:
        _add(errors, "apply", "available_hosts is required for host ownership")
    if service_grants is None:
        _add(errors, "apply", "service_grants is required for apply authorization")
    errors.extend(
        validate_descriptor(
            document,
            expected_host="tweaks",
            package_ports=package_ports,
            package_files=package_files,
            service_grants=service_grants,
            timezone_catalog=catalog,
            installed_packages=installed,
            available_hosts=available,
        )
    )
    control = _control_by_id(document, control_id)
    if control is None:
        errors.append(f"apply: control {control_id!r} is not uniquely defined")
        return errors

    if (
        not _is_text(state_revision)
        or not state_revision.strip()
        or len(state_revision) > 128
    ):
        _add(errors, "apply", "state_revision is required")
    elif (
        not _is_text(current_state_revision)
        or not current_state_revision.strip()
        or state_revision != current_state_revision
    ):
        _add(errors, "apply", "state_revision is stale")

    if not _is_text(vehicle_state):
        state = "unknown"
    else:
        state = vehicle_state.strip().lower()
        if state not in {"parked", "driving", "unknown"}:
            state = "unknown"
    if state == "unknown":
        _add(errors, "apply", "vehicle state unknown — changes locked")
    elif control.get("allow_driving", False) is not True and state != "parked":
        _add(errors, "apply", "vehicle is not parked — changes locked")

    kind = control.get("kind")
    if kind == "action":
        if run is not True:
            _add(errors, "apply", "action requires run: true")
        _validate_control_value(control, value, catalog, errors, "apply")
        return errors

    _validate_control_value(control, value, catalog, errors, "apply")
    return errors


def validate_apply_response(
    response: object,
    *,
    host: str,
    control: Mapping[str, Any],
    timezone_catalog: Iterable[str] | None = None,
) -> list[str]:
    """Validate the confirmed state returned by an apply endpoint."""
    errors: list[str] = []
    if not isinstance(response, dict):
        return ["response: must be a JSON object"]
    if not _is_text(host) or host not in HOSTS:
        _add(errors, "response", f"unknown host {host!r}")
    if host != "tweaks":
        _add(errors, "response", "v1 apply responses are tweaks controls only")
    unknown = sorted(set(response) - {"host", "id", "state_revision", "status", "value", "error"})
    if unknown:
        _add(errors, "response", f"unknown field(s): {', '.join(unknown)}")
    if response.get("host") != host:
        _add(errors, "response", "host does not match the request")
    control_id = control.get("id")
    if response.get("id") != control_id:
        _add(errors, "response", "id does not match the request")
    revision = response.get("state_revision")
    if not _is_text(revision) or not revision.strip() or len(revision) > 128:
        _add(errors, "response", "state_revision must be a non-empty opaque string")
    status = response.get("status")
    if status not in APPLY_STATUSES:
        _add(errors, "response", f"status must be one of {', '.join(APPLY_STATUSES)}")
    if status == "error":
        error = response.get("error")
        if not _is_text(error) or not error.strip():
            _add(errors, "response", "error status requires a non-empty error message")
        if "value" in response:
            _add(errors, "response", "error status must not carry a confirmed value")
    elif status in {"applied", "unchanged"}:
        catalog = _timezone_catalog(timezone_catalog)
        _validate_control_value(
            control, response.get("value", _MISSING), catalog, errors, "response"
        )
    return errors


def _load_json(path: Path) -> object:
    with path.open("r", encoding="utf-8") as handle:
        return json.load(handle)


def _load_timezones(path: Path) -> list[str]:
    values = []
    for line in path.read_text(encoding="utf-8").splitlines():
        line = line.strip()
        if line and not line.startswith("#"):
            values.append(line)
    return values


def main(argv: Sequence[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description="Validate a ui.contributions@1 descriptor")
    parser.add_argument("descriptor", type=Path)
    parser.add_argument("--host", choices=sorted(HOSTS), default=None)
    parser.add_argument("--ports", type=Path, default=None,
                        help="JSON service package -> declared HTTP port")
    parser.add_argument("--files", type=Path, default=None,
                        help="JSON package -> {relative path: sha256} receipt map")
    parser.add_argument("--timezones", type=Path, default=None,
                        help="newline-delimited installed IANA catalog")
    parser.add_argument("--registry", action="store_true",
                        help="validate a published registry document, not a descriptor")
    args = parser.parse_args(argv)
    try:
        document = _load_json(args.descriptor)
        ports = _load_json(args.ports) if args.ports else None
        files = _load_json(args.files) if args.files else None
        timezones = _load_timezones(args.timezones) if args.timezones else None
    except (OSError, json.JSONDecodeError) as error:
        print(f"ERROR: {error}", file=sys.stderr)
        return 2

    if args.registry:
        host = args.host or document.get("host")
        if host not in HOSTS:
            print(f"ERROR: unknown registry host {host!r}", file=sys.stderr)
            return 2
        errors = validate_registry_document(
            document,
            host=host,
            package_ports=ports,
            package_files=files,
            timezone_catalog=timezones,
        )
    else:
        errors = validate_descriptor(
            document,
            expected_host=args.host,
            package_ports=ports,
            package_files=files,
            timezone_catalog=timezones,
        )
    if errors:
        for error in errors:
            print(error, file=sys.stderr)
        return 1
    if args.registry:
        print(
            f"OK {CONTRACT} registry host={document.get('host')} "
            f"state_revision={document.get('state_revision')} "
            f"descriptors={len(document.get('descriptors', []))} "
            f"tombstones={len(document.get('tombstones', []))}"
        )
    else:
        print(
            f"OK {CONTRACT} host={document.get('host')} "
            f"type={document.get('type')} package={document.get('package')}"
        )
    return 0


if __name__ == "__main__":
    sys.exit(main())
