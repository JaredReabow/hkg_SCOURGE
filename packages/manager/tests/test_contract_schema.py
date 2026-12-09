#!/usr/bin/env python3
# SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
# SPDX-License-Identifier: AGPL-3.0-only
"""Validate the shared contract fixtures against the manager's JSON schemas.

The Rust parser is authoritative; this test keeps the two shipped schemas
honest for the keywords they actually use. It carries a first-party subset
validator instead of the third-party `jsonschema` package (the gate runs
offline) and one fixture per rule that the schema and the parser must agree
on. `packages/manager/crates/scourge-core` reads the same fixture files, so a
schema and a parser that drift apart on a fixture fail the gate.
"""

import json
import re
import sys
from pathlib import Path

HERE = Path(__file__).resolve().parent
MANAGER = HERE.parent
CONTRACT = MANAGER / "contract"
FIXTURES = CONTRACT / "fixtures"

ANNOTATIONS = {"description", "default", "title", "$schema", "$id", "$defs", "$comment"}


class SchemaError(Exception):
    """One schema violation, with the instance path that produced it."""


def resolve_ref(root, ref):
    if not ref.startswith("#/"):
        raise SchemaError(f"unsupported $ref {ref!r}; only local #/$defs paths are read")
    node = root
    for part in ref[2:].split("/"):
        if part not in node:
            raise SchemaError(f"dangling $ref {ref!r}")
        node = node[part]
    return node


def type_matches(value, name):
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


def matches(schema, value, root):
    try:
        validate(schema, value, root)
    except SchemaError:
        return False
    return True


def validate(schema, value, root, path="$"):
    if not isinstance(schema, dict):
        raise SchemaError(f"{path}: schema node is not an object")

    # Draft 2020-12 applies the siblings of $ref as well.
    if "$ref" in schema:
        validate(resolve_ref(root, schema["$ref"]), value, root, path)

    for keyword, sub in schema.items():
        if keyword == "$ref" or keyword in ANNOTATIONS:
            continue
        if keyword == "type":
            names = [sub] if isinstance(sub, str) else sub
            if not any(type_matches(value, name) for name in names):
                raise SchemaError(f"{path}: expected type {sub}, got {kind(value)}")
        elif keyword == "const":
            if value != sub:
                raise SchemaError(f"{path}: expected const {sub!r}, got {value!r}")
        elif keyword == "enum":
            if value not in sub:
                raise SchemaError(f"{path}: {value!r} is not one of {sub}")
        elif keyword == "minLength":
            if isinstance(value, str) and len(value) < sub:
                raise SchemaError(f"{path}: {value!r} is shorter than {sub}")
        elif keyword == "maxLength":
            if isinstance(value, str) and len(value) > sub:
                raise SchemaError(f"{path}: {value!r} is longer than {sub}")
        elif keyword == "pattern":
            if not isinstance(value, str):
                raise SchemaError(f"{path}: pattern on a non-string")
            if re.fullmatch(sub, value) is None:
                raise SchemaError(f"{path}: {value!r} does not match {sub!r}")
        elif keyword == "minimum":
            if numeric(value) and value < sub:
                raise SchemaError(f"{path}: {value} is below the minimum {sub}")
        elif keyword == "maximum":
            if numeric(value) and value > sub:
                raise SchemaError(f"{path}: {value} is above the maximum {sub}")
        elif keyword == "required":
            if not isinstance(value, dict):
                raise SchemaError(f"{path}: required on a non-object")
            missing = [name for name in sub if name not in value]
            if missing:
                raise SchemaError(f"{path}: missing required {missing}")
        elif keyword == "properties":
            if isinstance(value, dict):
                for name, node in sub.items():
                    if name in value:
                        validate(node, value[name], root, f"{path}.{name}")
        elif keyword == "additionalProperties":
            if isinstance(value, dict):
                known = set(schema.get("properties", {}))
                extra = [name for name in value if name not in known]
                if sub is False and extra:
                    raise SchemaError(f"{path}: additional properties {extra}")
                if isinstance(sub, dict):
                    for name in extra:
                        validate(sub, value[name], root, f"{path}.{name}")
        elif keyword == "items":
            if isinstance(value, list):
                for index, item in enumerate(value):
                    validate(sub, item, root, f"{path}[{index}]")
        elif keyword == "minItems":
            if isinstance(value, list) and len(value) < sub:
                raise SchemaError(f"{path}: {len(value)} items, minimum {sub}")
        elif keyword == "uniqueItems":
            if sub and isinstance(value, list):
                seen = set()
                for item in value:
                    key = json.dumps(item, sort_keys=True)
                    if key in seen:
                        raise SchemaError(f"{path}: duplicate item {key}")
                    seen.add(key)
        elif keyword == "propertyNames":
            if isinstance(value, dict):
                for name in value:
                    validate(sub, name, root, f"{path}.{name}<name>")
        elif keyword == "oneOf":
            matched = [index for index, node in enumerate(sub) if matches(node, value, root)]
            if len(matched) != 1:
                raise SchemaError(f"{path}: matches {len(matched)} oneOf branches, need exactly 1")
        elif keyword == "anyOf":
            if not any(matches(node, value, root) for node in sub):
                raise SchemaError(f"{path}: matches no anyOf branch")
        elif keyword == "allOf":
            for node in sub:
                validate(node, value, root, path)
        elif keyword == "not":
            if matches(sub, value, root):
                raise SchemaError(f"{path}: matches a `not` schema")
        else:
            raise SchemaError(f"{path}: unsupported keyword {keyword!r}")


def numeric(value):
    return isinstance(value, (int, float)) and not isinstance(value, bool)


def kind(value):
    if isinstance(value, bool):
        return "boolean"
    if isinstance(value, dict):
        return "object"
    if isinstance(value, list):
        return "array"
    if isinstance(value, str):
        return "string"
    if isinstance(value, int):
        return "integer"
    if isinstance(value, float):
        return "number"
    if value is None:
        return "null"
    return type(value).__name__


def load(path):
    return json.loads(path.read_text())


def check_fixture(failures, schema, name, expect_valid):
    path = FIXTURES / name
    document = load(path)
    try:
        validate(schema, document, schema)
    except SchemaError as error:
        if expect_valid:
            failures.append(f"{name}: expected a valid document, got {error}")
        return
    if not expect_valid:
        failures.append(f"{name}: expected the schema to reject it, it passed")


def check_pattern(failures, schema, node, label, accepted, rejected):
    for value in accepted:
        try:
            validate(node, value, schema)
        except SchemaError as error:
            failures.append(f"{label}: {value!r} must be accepted, got {error}")
    for value in rejected:
        if matches(node, value, schema):
            failures.append(f"{label}: {value!r} must be rejected, the schema accepted it")


def main():
    failures = []
    manifest_schema = load(CONTRACT / "manifest-v2.schema.json")
    catalog_schema = load(CONTRACT / "adoption-catalog-v2.schema.json")

    for name in (
        "manifest-valid.json",
        "manifest-valid-contribution.json",
        "manifest-valid-tile.json",
    ):
        check_fixture(failures, manifest_schema, name, True)
    for name in (
        "manifest-invalid-contribution.json",
        "manifest-invalid-tile.json",
        "manifest-invalid-prior.json",
        "manifest-invalid-payload.json",
        "manifest-invalid-payload-dot.json",
        "manifest-invalid-destination-dot.json",
        "manifest-invalid-id.json",
        "manifest-invalid-lineage.json",
        "manifest-invalid-data.json",
    ):
        check_fixture(failures, manifest_schema, name, False)

    for name in (
        "adoption-valid.json",
        "adoption-valid-owner-link.json",
        "adoption-valid-id-dotted.json",
        "adoption-valid-id-alnum.json",
        "adoption-valid-service-unit.json",
    ):
        check_fixture(failures, catalog_schema, name, True)
    for name in (
        "adoption-invalid-inventory.json",
        "adoption-invalid-inventory-empty.json",
        "adoption-invalid-inventory-trailing.json",
        "adoption-invalid-external.json",
        "adoption-invalid-external-dot.json",
        "adoption-invalid-external-dotdot.json",
        "adoption-invalid-account-srv.json",
        "adoption-invalid-account-media.json",
        "adoption-invalid-owner-link.json",
        "adoption-invalid-owner-link-trailing.json",
        "adoption-invalid-id-dot.json",
        "adoption-invalid-id-dotdot.json",
        "adoption-invalid-id-dotdot-substring.json",
        "adoption-invalid-id-leading-dash.json",
        "adoption-invalid-id-separator.json",
        "adoption-invalid-service-unit.json",
    ):
        check_fixture(failures, catalog_schema, name, False)

    # Isolation check: an invalid fixture must fail on the rule it exists for,
    # so it cannot pass by tripping an unrelated constraint.
    for name, schema, path in (
        ("manifest-invalid-payload.json", manifest_schema, "$.payload[0].path"),
        ("manifest-invalid-payload-dot.json", manifest_schema, "$.payload[0].path"),
        ("manifest-invalid-tile.json", manifest_schema, "$.ui.tiles[0].tile_qml"),
        ("adoption-invalid-inventory-empty.json", catalog_schema, "$.packages[0].inventory_path"),
        ("adoption-invalid-inventory-trailing.json", catalog_schema, "$.packages[0].inventory_path"),
        ("adoption-invalid-id-dot.json", catalog_schema, "$.packages[0].package"),
        ("adoption-invalid-id-dotdot.json", catalog_schema, "$.packages[0].legacy_id"),
        ("adoption-invalid-id-dotdot-substring.json", catalog_schema, "$.packages[0].package"),
        ("adoption-invalid-id-leading-dash.json", catalog_schema, "$.packages[0].legacy_id"),
        ("adoption-invalid-id-separator.json", catalog_schema, "$.packages[0].package"),
        ("adoption-invalid-service-unit.json", catalog_schema, "$.packages[0].service"),
    ):
        document = load(FIXTURES / name)
        try:
            validate(schema, document, schema)
        except SchemaError as error:
            if path not in str(error):
                failures.append(f"{name}: rejected at the wrong node: {error}")
        else:
            failures.append(f"{name}: expected the schema to reject it, it passed")

    # The rules behind the fixtures, one case per shape the parser distinguishes.
    catalog_defs = catalog_schema["$defs"]
    check_pattern(
        failures,
        catalog_schema,
        catalog_defs["package"]["properties"]["inventory_path"],
        "inventory_path",
        accepted=["/rw_data/battery", "/rw_data/wifi", "/rw_data/legacy/sub"],
        rejected=["/rw_data/", "/rw_data//x", "/rw_data/./x", "/rw_data/../x", "/rw_data/x/",
                  "/app/share/legacy", "/etc/legacy", "/rw_data", "rw_data/x", "/rw_data/x/."],
    )
    check_pattern(
        failures,
        catalog_schema,
        catalog_defs["externalFile"]["properties"]["path"],
        "external path",
        accepted=["/etc/systemd/system/legacy.service", "/etc/systemd/system/battery-daemon.service",
                  "/etc/systemd/system/a..b.service"],
        rejected=["/usr/bin/legacy", "/etc/systemd/system/nested/legacy.service",
                  "/etc/systemd/system/", "/etc/legacy.service", "/app/x.service",
                  "/etc/systemd/system/.", "/etc/systemd/system/.."],
    )
    # Catalog ids name a directory under backups/, so the schema rule is the
    # strict one: one component, no '..', and no trailing '.' or '-'.
    for label in ("legacy_id", "package"):
        check_pattern(
            failures,
            catalog_schema,
            catalog_defs["package"]["properties"][label],
            f"catalog {label}",
            accepted=["battery.legacy", "wifi1b", "battery", "a.b", "legacy-app"],
            rejected=["", ".", "..", "a..b", "-x", "x/../y", "x.", "x-", "Battery",
                      "a" * 65, ".hidden", "x/y"],
        )
    # A declared legacy unit is a systemd unit name; empty means no unit.
    check_pattern(
        failures,
        catalog_schema,
        catalog_defs["package"]["properties"]["service"],
        "legacy service",
        accepted=["", "battery-daemon.service", "wifi1b-daemon.service", "a:b_c.d@e.service"],
        rejected=["--now", "../../evil.service", "x.service/../y", ".service",
                  "battery-daemon", "battery daemon.service", "-x.service", "/etc/x.service"],
    )
    check_pattern(
        failures,
        catalog_schema,
        catalog_defs["ownerLink"]["properties"]["target"],
        "owner link target",
        accepted=["2026-01", "foo/bar", "a/b"],
        rejected=["", "/etc/passwd", ".", "..", "./x", "a/../b", "a/.", "a/./b",
                  "foo/bar/", "foo//bar", "../etc/passwd"],
    )
    # A1 keeps every managed path under the /rw_data inventory and refuses
    # /app: the schema's static reach is /rw_data, not the whole allowlist.
    for label, node in (
        ("managed file path", catalog_defs["file"]["properties"]["path"]),
        ("owner data path", catalog_defs["set"]["properties"]["owner_data"]["items"]),
        ("owner link path", catalog_defs["ownerLink"]["properties"]["path"]),
    ):
        check_pattern(
            failures,
            catalog_schema,
            node,
            label,
            accepted=["/rw_data/legacy/bin", "/rw_data/legacy/backup"],
            rejected=["/etc/legacy", "/app/share/legacy/qml/x", "/usr/bin/legacy", "/srv/x",
                      "/rw_data/legacy/./bin", "/rw_data/legacy/../bin", "/rw_data//legacy",
                      "/rw_data/legacy/bin/", "/rw_data/legacy/bin%2e"],
        )
    check_pattern(
        failures,
        catalog_schema,
        catalog_defs["restoreSource"],
        "restore source",
        accepted=["/rw_data/legacy/backup/latest", "/media", "/media/legacy-backup"],
        rejected=["/etc/legacy", "/app/share/legacy", "/srv/x", "/media/../x", "/media/./x",
                  "/media//x", "/media/x/", "/medias/x"],
    )
    check_pattern(
        failures,
        catalog_schema,
        catalog_defs["account"]["properties"]["path"],
        "account path",
        accepted=["/etc/passwd", "/rw_data/legacy/shadow"],
        rejected=["/srv/x", "/media/x", "/etc/./passwd", "/etc/passwd/", "/etc//passwd", "etc/passwd"],
    )
    manifest_defs = manifest_schema["$defs"]
    check_pattern(
        failures,
        manifest_schema,
        manifest_defs["payloadPath"],
        "payload path",
        accepted=["bin/daemon", "bin/daemon.bin"],
        rejected=["", "/bin/daemon", "../etc/passwd", "bin/../daemon", "bin/./daemon",
                  "bin//daemon", "bin/", "a%2e/b", "a?b", "a#b"],
    )
    # A relative tile path uses the payload rule: a '..' substring in a file
    # name is legal, a raw '.'/'..'/empty component is not.
    check_pattern(
        failures,
        manifest_schema,
        manifest_defs["tileRelativePath"],
        "tile relative path",
        accepted=["scourge-packages/fixture/a..b.qml", "scourge-packages/fixture/Page.qml",
                  "scourge-packages/fixture/icon.png"],
        rejected=["scourge-packages/fixture/../x.qml", "scourge-packages/fixture/./x.qml",
                  "/scourge-packages/fixture/x.qml", "scourge-packages//x.qml",
                  "scourge-packages/fixture/", "scourge-packages/fixture/a%2e.qml",
                  "scourge-packages/fixture/x.qml?y", "fixture/x.qml"],
    )
    check_pattern(
        failures,
        manifest_schema,
        manifest_defs["contributionPath"],
        "contribution path",
        accepted=["scourge-packages/fixture/Page.qml", "scourge-packages/fixture/Import.qml",
                  "scourge-packages/battery/js/logic.js"],
        rejected=["scourge-packages/fixture/a..b.qml", "scourge-packages/fixture/a...qml",
                  "/scourge-packages/fixture/Page.qml", "scourge-packages/fixture//Page.qml",
                  "scourge-packages/fixture/./Page.qml", "scourge-packages/fixture/", "app/Page.qml",
                  "scourge-packages/fixture/a%2e.qml"],
    )
    check_pattern(
        failures,
        manifest_schema,
        manifest_defs["destination"],
        "destination",
        accepted=["/rw_data/fixture/bin", "/etc/systemd/system/fixture.service"],
        rejected=["/etc/../passwd", "/etc/./x", "/srv/x", "etc/x", "/etc/x%2e", "/etc/x?y",
                  "/etc/x#y", "/rw_data/fixture/./bin/daemon", "/rw_data//x", "/rw_data/x/"],
    )
    check_pattern(
        failures,
        manifest_schema,
        manifest_defs["sha256"],
        "prior sha256",
        accepted=["a" * 64, "A" * 64, "0123456789abcdef" * 4],
        rejected=["g" * 64, "abc", "a" * 63, "a" * 65],
    )
    check_pattern(
        failures,
        manifest_schema,
        manifest_defs["packageId"],
        "package id",
        accepted=["battery", "a.b", "a-b", "legacy-app"],
        rejected=["", ".fixture", "a..b", "-fixture", "Battery", "a" * 65],
    )
    check_pattern(
        failures,
        manifest_schema,
        manifest_schema["properties"]["lineage"],
        "lineage",
        accepted=["scourge.battery", "scourge.legacy.battery"],
        rejected=["", ".x", "a..b", "-x", "scourge.", "A.b"],
    )
    check_pattern(
        failures,
        manifest_schema,
        manifest_defs["dataPath"],
        "data path",
        accepted=["/rw_data/battery", "/home/car/data"],
        rejected=["/etc/x", "/rw_data/./x", "/rw_data//x", "/rw_data/x/", "rw_data/x", "/app/x"],
    )

    if failures:
        for failure in failures:
            print(f"FAIL: {failure}", file=sys.stderr)
        print(f"FAIL: contract schema fixtures ({len(failures)} problem(s))", file=sys.stderr)
        return 1
    print("PASS: contract schema fixtures")
    return 0


if __name__ == "__main__":
    sys.exit(main())
