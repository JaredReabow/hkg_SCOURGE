#!/usr/bin/env python3
# SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
# SPDX-License-Identifier: AGPL-3.0-only
"""Shared schema-2 manifest helpers for the Battery package build.

This module deliberately has no third-party dependencies. It validates the
subset of docs/25 that the Battery package uses, stages nothing itself, and
signs a bundle with OpenSSL's Ed25519 implementation (or the pinned manager
binary when one is supplied).

The manager currently implements schema 1. This is the target schema-2 shape
from docs/25; the bundle is marked WIP/offline-only and is not car-validated.
"""

from __future__ import annotations

import base64
import hashlib
import json
import os
import re
import shutil
import subprocess
import tempfile
from pathlib import Path
from typing import Any

SCHEMA = 2
HEX64 = re.compile(r"^[0-9a-f]{64}$")
ID_RE = re.compile(r"^[a-z0-9][a-z0-9.-]{0,63}$")
TOKEN_RE = re.compile(r"^\{\{([A-Za-z0-9_:./-]+)\}\}$")

PACKAGE_ID = "battery"
LINEAGE = "scourge.battery"
FIRMWARE = "NE_E.EUR.S5W_L.001.001.260128"
ADAPTER_COMPONENT = (
    "/app/share/AppHomeScreen/qml_eco3.0/component/scourge-packages/battery/"
)
ADAPTER_HOME = (
    "/app/share/AppHomeScreen/qml_eco3.0/HomeScreen/scourge-packages/battery/"
)
PACKAGE_BIN = "/app/share/scourge/packages/battery/"
DATA_PREFIX = "/rw_data/battery/"
UNIT_PATH = "/etc/systemd/system/battery-daemon.service"
VENDOR_SOURCE = "/usr/bin/dbus-send"
VENDOR_DEST = "/app/share/scourge/packages/battery/bin/CANService"
SYSTEM_CHANGE_KINDS = {"vendor-copy", "home-ui-refresh"}
PRIOR_KINDS = {"absent", "sha256", "installed", "any_of"}


class ManifestError(ValueError):
    """A generated manifest would not be safe to hand to the manager."""


def sha256_file(path: Path) -> str:
    digest = hashlib.sha256()
    with path.open("rb") as handle:
        for chunk in iter(lambda: handle.read(1024 * 1024), b""):
            digest.update(chunk)
    return digest.hexdigest()


def sha256_bytes(data: bytes) -> str:
    return hashlib.sha256(data).hexdigest()


def load_json(path: Path) -> Any:
    try:
        return json.loads(path.read_text(encoding="utf-8"))
    except FileNotFoundError as exc:
        raise ManifestError(f"missing file: {path}") from exc
    except json.JSONDecodeError as exc:
        raise ManifestError(f"invalid JSON in {path}: {exc}") from exc


def dump_json(path: Path, value: Any) -> None:
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text(
        json.dumps(value, indent=2, ensure_ascii=False) + "\n",
        encoding="utf-8",
    )


def inside(path: str, prefix: str) -> bool:
    return path.startswith(prefix)


def allowed_destination(path: str) -> bool:
    return (
        inside(path, PACKAGE_BIN)
        or inside(path, ADAPTER_COMPONENT)
        or inside(path, ADAPTER_HOME)
        or inside(path, DATA_PREFIX)
        or path == UNIT_PATH
    )


def prior_from_values(values: list[str]) -> dict[str, Any]:
    if not values:
        return {"kind": "absent"}
    return {"kind": "any_of", "values": values}


def _check_hex(value: Any, label: str) -> None:
    if not isinstance(value, str) or not HEX64.match(value):
        raise ManifestError(f"{label} is not a 64-hex sha256: {value!r}")
    if set(value) == {"0"}:
        raise ManifestError(f"{label} is an all-zero placeholder")


def _check_prior(prior: Any, label: str, allow_empty: bool = False) -> None:
    if not isinstance(prior, dict):
        raise ManifestError(f"{label} prior is not an object")
    kind = prior.get("kind")
    if kind not in PRIOR_KINDS:
        raise ManifestError(f"{label} has unknown prior kind {kind!r}")
    if kind == "sha256":
        _check_hex(prior.get("value"), f"{label} prior")
    elif kind == "any_of":
        values = prior.get("values")
        if not isinstance(values, list):
            raise ManifestError(f"{label} prior.values is not a list")
        if not values and not allow_empty:
            raise ManifestError(f"{label} prior.any_of is empty")
        for value in values:
            _check_hex(value, f"{label} prior value")


def validate_manifest(
    manifest: dict[str, Any],
    payload_dir: Path | None = None,
) -> None:
    """Validate the schema-2 subset used by the Battery package."""
    if not isinstance(manifest, dict):
        raise ManifestError("manifest is not an object")
    if manifest.get("schema") != SCHEMA:
        raise ManifestError(f"manifest schema is not {SCHEMA}")
    if manifest.get("id") != PACKAGE_ID:
        raise ManifestError("manifest id is not battery")
    if not ID_RE.match(str(manifest.get("id", ""))):
        raise ManifestError("manifest id is invalid")
    if manifest.get("lineage") != LINEAGE:
        raise ManifestError("manifest lineage is not scourge.battery")
    if not str(manifest.get("version", "")).strip():
        raise ManifestError("manifest version is empty")
    if manifest.get("display_name") != "Battery":
        raise ManifestError("manifest display_name is not Battery")
    if manifest.get("class") != "app":
        raise ManifestError("manifest class is not app")
    if manifest.get("scope") != "package":
        raise ManifestError("manifest scope is not package")
    if manifest.get("protected") is not False or manifest.get("removable") is not True:
        raise ManifestError("battery must be an unprotected removable package")
    if manifest.get("requires_reboot") is not False:
        raise ManifestError("battery must not require a reboot")
    if manifest.get("firmware") != [FIRMWARE]:
        raise ManifestError("manifest firmware list is not the 260128 target")
    if manifest.get("arch") != ["x86_64"]:
        raise ManifestError("manifest arch list is not x86_64")
    if not str(manifest.get("manager_min", "")).strip():
        raise ManifestError("manifest manager_min is empty")

    # UI: exactly one adapter tile/page and no package contributions (docs/26
    # is still pending; this package does not fork that contract).
    ui = manifest.get("ui")
    if not isinstance(ui, dict):
        raise ManifestError("manifest ui is not an object")
    if set(ui) - {"tiles"}:
        raise ManifestError("ui accepts only tiles in the Phase 1A model")
    tiles = ui.get("tiles")
    if not isinstance(tiles, list) or len(tiles) != 1:
        raise ManifestError("battery must declare exactly one adapter tile")
    tile = tiles[0]
    if tile.get("tile_id") != "battery":
        raise ManifestError("tile_id is not battery")
    if not isinstance(tile.get("order"), int):
        raise ManifestError("tile order is not an integer")
    if not str(tile.get("tile_qml", "")).startswith(ADAPTER_COMPONENT):
        raise ManifestError("tile_qml is not on the adapter component path")
    if not str(tile.get("page_qml", "")).startswith(ADAPTER_HOME):
        raise ManifestError("page_qml is not on the adapter page path")
    if not str(tile.get("icon", "")).startswith(ADAPTER_COMPONENT + "assets/"):
        raise ManifestError("tile icon is not in the package asset path")

    # Relations/conflicts are capability declarations, not package deps.
    relations = manifest.get("relations")
    if not isinstance(relations, dict):
        raise ManifestError("manifest relations is not an object")
    for key in ("provides", "requires", "conflicts", "replaces"):
        if not isinstance(relations.get(key), list):
            raise ManifestError(f"relations.{key} is not a list")
    for req in relations["requires"]:
        if not isinstance(req, dict) or not req.get("name"):
            raise ManifestError("requires entries need name")
        if not isinstance(req.get("version"), int) or req["version"] == 0:
            raise ManifestError("requires entries need a non-zero integer version")
    for con in relations["conflicts"]:
        if not isinstance(con, dict) or not con.get("name"):
            raise ManifestError("conflicts entries need name")
        if not isinstance(con.get("version"), int) or con["version"] == 0:
            raise ManifestError("conflicts entries need a non-zero integer version")
        if con.get("severity") not in ("hard", "soft"):
            raise ManifestError("conflict severity must be hard or soft")

    # Payload index.
    payload = manifest.get("payload")
    if not isinstance(payload, list) or not payload:
        raise ManifestError("manifest payload is empty")
    payload_by_path: dict[str, dict[str, Any]] = {}
    for item in payload:
        if not isinstance(item, dict):
            raise ManifestError("payload entry is not an object")
        member = item.get("path")
        if not isinstance(member, str) or not member or member.startswith("/"):
            raise ManifestError(f"invalid payload path: {member!r}")
        if ".." in Path(member).parts:
            raise ManifestError(f"payload path escapes the bundle: {member}")
        if member in payload_by_path:
            raise ManifestError(f"duplicate payload member: {member}")
        _check_hex(item.get("sha256"), f"payload {member}")
        if not isinstance(item.get("size"), int) or item["size"] < 0:
            raise ManifestError(f"payload {member} size is invalid")
        if member == VENDOR_DEST.rsplit("/", 1)[-1] or member.endswith("/CANService"):
            raise ManifestError("vendor CANService must not be a payload member")
        payload_by_path[member] = item

    files = manifest.get("files")
    if not isinstance(files, list) or not files:
        raise ManifestError("manifest files is empty")
    destinations: set[str] = set()
    file_payloads: set[str] = set()
    for entry in files:
        if not isinstance(entry, dict):
            raise ManifestError("file entry is not an object")
        member = entry.get("payload")
        dest = entry.get("destination")
        if member not in payload_by_path:
            raise ManifestError(f"file references unknown payload: {member!r}")
        if not isinstance(dest, str) or not dest.startswith("/"):
            raise ManifestError(f"invalid destination: {dest!r}")
        if not allowed_destination(dest):
            raise ManifestError(f"destination is outside the package scope: {dest}")
        if dest in destinations:
            raise ManifestError(f"duplicate destination: {dest}")
        destinations.add(dest)
        file_payloads.add(member)
        _check_hex(entry.get("sha256"), f"file {dest}")
        if entry.get("sha256") != payload_by_path[member]["sha256"]:
            raise ManifestError(f"file/payload sha256 mismatch: {dest}")
        if entry.get("size") != payload_by_path[member]["size"]:
            raise ManifestError(f"file/payload size mismatch: {dest}")
        if not isinstance(entry.get("mode"), int) or entry["mode"] & ~0o7777:
            raise ManifestError(f"invalid mode on {dest}")
        if not isinstance(entry.get("uid"), int) or not isinstance(entry.get("gid"), int):
            raise ManifestError(f"invalid uid/gid on {dest}")
        _check_prior(entry.get("prior"), dest)
    if file_payloads != set(payload_by_path):
        raise ManifestError("payload has unreferenced members")

    # Services and data must be package-owned.
    services = manifest.get("services")
    if not isinstance(services, list) or len(services) != 1:
        raise ManifestError("battery must declare exactly one service")
    service = services[0]
    if service.get("unit") != "battery-daemon.service":
        raise ManifestError("service unit is not battery-daemon.service")
    if service.get("enable") is not True:
        raise ManifestError("battery service must be enabled")
    if service.get("start") not in ("try", "require"):
        raise ManifestError("service start must be try or require")
    if service.get("runtime_control") is not False:
        raise ManifestError("battery service must not expose runtime control")
    if UNIT_PATH not in destinations:
        raise ManifestError("service unit is not installed by the file list")

    data = manifest.get("data")
    if not isinstance(data, list) or len(data) != 1:
        raise ManifestError("battery must declare exactly one data directory")
    if data[0].get("path") != "/rw_data/battery" or data[0].get("purge_on_remove") is not False:
        raise ManifestError("/rw_data/battery must be preserved on remove")

    perms = manifest.get("permissions")
    if not isinstance(perms, dict) or perms.get("micom") not in ([], None):
        raise ManifestError("battery declares unsupported micom grants")

    # System changes: only the enumerated vendor copy + manager refresh.
    changes = manifest.get("system_changes")
    if not isinstance(changes, list) or not changes:
        raise ManifestError("system_changes is empty")
    see_vendor = False
    for change in changes:
        if not isinstance(change, dict):
            raise ManifestError("system change is not an object")
        kind = change.get("kind")
        if kind not in SYSTEM_CHANGE_KINDS:
            raise ManifestError(f"unknown system change kind: {kind!r}")
        if kind == "vendor-copy":
            # Phase 1A SystemChange::VendorCopy is strict: only these keys.
            if set(change) != {"kind", "source", "destination", "sha256", "mode"}:
                raise ManifestError("vendor-copy has fields outside the strict model")
            if not str(change.get("source", "")).startswith("/"):
                raise ManifestError("vendor-copy source is not absolute")
            if change.get("destination") != VENDOR_DEST:
                raise ManifestError("vendor-copy destination is not CANService")
            if not allowed_destination(VENDOR_DEST):
                raise ManifestError("vendor-copy destination is outside the package scope")
            _check_hex(change.get("sha256"), "vendor-copy")
            if change.get("mode") != 0o755:
                raise ManifestError("vendor-copy mode must be 0755")
            see_vendor = True
        elif kind == "home-ui-refresh":
            if set(change) != {"kind"}:
                raise ManifestError("home-ui-refresh takes no fields in the model")
    if not see_vendor:
        raise ManifestError("missing hash-pinned vendor-copy for CANService")

    # Adoption inventory: exact known variants, never a best-effort overwrite.
    adopt = manifest.get("adopt")
    if adopt is not None:
        if not isinstance(adopt, dict) or set(adopt) != {"legacy_id", "inventory_path"}:
            raise ManifestError("adopt must be the single {legacy_id, inventory_path} object")
        if adopt.get("legacy_id") == manifest.get("id"):
            raise ManifestError("adopt legacy_id must differ from the package id")
        if not str(adopt.get("inventory_path", "")).startswith("/"):
            raise ManifestError("adopt inventory_path is not absolute")

    validation = manifest.get("validation")
    levels = {"unvalidated", "offline-validated", "vm-validated",
              "car-validated", "wip"}
    if not isinstance(validation, dict) or validation.get("level") not in levels:
        raise ManifestError("validation.level is invalid")
    if validation.get("level") == "car-validated":
        raise ManifestError("this package is not car-validated")
    facets = validation.get("facets")
    if not isinstance(facets, list) or not facets:
        raise ManifestError("validation.facets is empty")
    for facet in facets:
        if not isinstance(facet, dict) or set(facet) - {"name", "level", "note"}:
            raise ManifestError("validation facet must be {name, level, note}")
        if not facet.get("name") or facet.get("level") not in levels:
            raise ManifestError("validation facet name/level is invalid")

    raw = json.dumps(manifest, sort_keys=True)
    if "{{" in raw or "}}" in raw:
        raise ManifestError("unresolved template token in manifest")

    if payload_dir is not None:
        for member, item in payload_by_path.items():
            path = payload_dir / member
            if not path.is_file() or path.is_symlink():
                raise ManifestError(f"payload member missing or symlinked: {member}")
            if path.stat().st_size != item["size"]:
                raise ManifestError(f"payload size mismatch: {member}")
            if sha256_file(path) != item["sha256"]:
                raise ManifestError(f"payload hash mismatch: {member}")


# --- Ed25519 signing (builder-side only) -------------------------------------


def _seed_to_pkcs8_pem(seed_hex: str) -> str:
    try:
        seed = bytes.fromhex(seed_hex)
    except ValueError as exc:
        raise ManifestError("signing seed is not hex") from exc
    if len(seed) != 32:
        raise ManifestError("signing seed must be 32 bytes")
    # RFC 8410 PKCS#8 v1 private key prefix for Ed25519.
    der = bytes.fromhex("302e020100300506032b657004220420") + seed
    body = base64.b64encode(der).decode("ascii")
    lines = [body[i:i + 64] for i in range(0, len(body), 64)]
    return ("-----BEGIN " + "PRIVATE KEY-----\n" + "\n".join(lines)
            + "\n-----END " + "PRIVATE KEY-----\n")


def sign_manifest(bundle_dir: Path, key_id: str, seed_hex: str) -> str:
    """Write manifest.sig. Returns the public key hex when OpenSSL is used."""
    manifest = bundle_dir / "manifest.json"
    if not manifest.is_file():
        raise ManifestError(f"cannot sign missing {manifest}")
    manager = os.environ.get("SCOURGE_PKG_BIN")
    if manager and Path(manager).is_file() and os.access(manager, os.X_OK):
        result = subprocess.run(
            [manager, "sign", str(bundle_dir), "--key-id", key_id,
             "--seed-hex", seed_hex],
            capture_output=True, text=True, check=False,
        )
        if result.returncode != 0:
            raise ManifestError(f"manager signing failed: {result.stderr.strip()}")
        return result.stdout.strip()

    openssl = shutil.which("openssl")
    if not openssl:
        raise ManifestError(
            "openssl is required for local Ed25519 signing; build the manager "
            "and set SCOURGE_PKG_BIN to use its signer instead"
        )
    with tempfile.TemporaryDirectory(prefix="battery-sign-") as tmp:
        tmpdir = Path(tmp)
        key = tmpdir / "key.pem"
        sig = tmpdir / "manifest.sig.bin"
        key.write_text(_seed_to_pkcs8_pem(seed_hex), encoding="ascii")
        result = subprocess.run(
            [openssl, "pkeyutl", "-sign", "-rawin", "-inkey", str(key),
             "-in", str(manifest), "-out", str(sig)],
            capture_output=True, text=True, check=False,
        )
        if result.returncode != 0:
            raise ManifestError(f"openssl signing failed: {result.stderr.strip()}")
        signature = sig.read_bytes()
        if len(signature) != 64:
            raise ManifestError("openssl returned a non-Ed25519 signature")
        envelope = {
            "alg": "ed25519",
            "key_id": key_id,
            "signature": signature.hex(),
        }
        (bundle_dir / "manifest.sig").write_text(
            json.dumps(envelope, indent=2) + "\n", encoding="utf-8"
        )
        pub = subprocess.run(
            [openssl, "pkey", "-in", str(key), "-pubout", "-outform", "DER"],
            capture_output=True, check=False,
        )
        if pub.returncode == 0 and len(pub.stdout) >= 32:
            return pub.stdout[-32:].hex()
    return ""


def verify_manifest_signature(bundle_dir: Path, public_key_pem: Path) -> bool:
    """Verify manifest.sig with OpenSSL. Builder/test helper only."""
    openssl = shutil.which("openssl")
    if not openssl:
        raise ManifestError("openssl is required to verify the signature")
    envelope = load_json(bundle_dir / "manifest.sig")
    try:
        signature = bytes.fromhex(envelope["signature"])
    except (KeyError, ValueError) as exc:
        raise ManifestError("manifest.sig is malformed") from exc
    with tempfile.TemporaryDirectory(prefix="battery-verify-") as tmp:
        sig = Path(tmp) / "sig.bin"
        sig.write_bytes(signature)
        result = subprocess.run(
            [openssl, "pkeyutl", "-verify", "-rawin", "-pubin",
             "-inkey", str(public_key_pem), "-sigfile", str(sig),
             "-in", str(bundle_dir / "manifest.json")],
            capture_output=True, text=True, check=False,
        )
        return result.returncode == 0


def public_key_pem_from_seed(seed_hex: str, dest: Path) -> None:
    openssl = shutil.which("openssl")
    if not openssl:
        raise ManifestError("openssl is required to derive the public key")
    with tempfile.TemporaryDirectory(prefix="battery-pub-") as tmp:
        key = Path(tmp) / "key.pem"
        key.write_text(_seed_to_pkcs8_pem(seed_hex), encoding="ascii")
        result = subprocess.run(
            [openssl, "pkey", "-in", str(key), "-pubout", "-out", str(dest)],
            capture_output=True, text=True, check=False,
        )
        if result.returncode != 0:
            raise ManifestError(f"openssl public-key derivation failed: {result.stderr.strip()}")
