#!/usr/bin/env python3
# SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
# SPDX-License-Identifier: AGPL-3.0-only
"""Build the schema-2 Battery package bundle.

The manifest is data: this builder stages package-owned files, computes their
sha256/size, fills the manifest template and (by default) signs the manifest.
It never stages vendor CANService bytes: that copy is declared as a
hash-pinned system change and applied by the manager from the unit's own
`/usr/bin/dbus-send`.

Usage:
  python3 package/generate_manifest.py --binary /tmp/stub --no-build
  python3 package/build_bundle.py --out /tmp/battery.scpkg \
      --seed-hex <64-hex> --key-id local-test
  SCOURGE_SIGNING_KEY=<hex> SCOURGE_KEY_ID=<id> \
      python3 package/build_bundle.py

Only use --unsigned for a local test bundle. The schema-2 planner is not on
main yet; this builder validates the manifest shape, not car applicability.
"""

from __future__ import annotations

import argparse
import base64
import hashlib
import json
import os
import re
import shutil
import subprocess
import sys
import tempfile
from pathlib import Path
from typing import Any

sys.path.insert(0, str(Path(__file__).resolve().parent))
import manifest_lib as lib  # noqa: E402

SCHEMA2 = 2
ID_RE = re.compile(r"^[a-z0-9][a-z0-9.-]{0,63}$")
HEX64_RE = re.compile(r"^[0-9a-f]{64}$")
TOKEN_RE = re.compile(r"^\{\{([A-Z0-9_]+)(?::([^}]+))?\}\}$")
PACKAGE_PREFIXES = (
    "/app/share/scourge/packages/battery/",
    "/app/share/AppHomeScreen/qml_eco3.0/component/scourge-packages/battery/",
    "/app/share/AppHomeScreen/qml_eco3.0/HomeScreen/scourge-packages/battery/",
    "/rw_data/battery/",
)
OWN_UNIT = "/etc/systemd/system/battery-daemon.service"
OEM_SOURCE_PARTS = {"input", "work", "out", "binroot", "third_party"}
OEM_SOURCE_NAMES = {"canservice", "dbus-send", "dbus-monitor"}
PRIOR_KINDS = {"absent", "sha256", "installed", "any_of"}
VALIDATION_LEVELS = {"unvalidated", "offline-validated", "vm-validated",
                     "car-validated", "wip"}
PKCS8_ED25519_PREFIX = bytes.fromhex("302e020100300506032b657004220420")


class BuildError(RuntimeError):
    pass


def sha256_bytes(data: bytes) -> str:
    return hashlib.sha256(data).hexdigest()


def sha256_file(path: Path) -> str:
    digest = hashlib.sha256()
    with path.open("rb") as handle:
        for chunk in iter(lambda: handle.read(1024 * 1024), b""):
            digest.update(chunk)
    return digest.hexdigest()


def load_json(path: Path) -> Any:
    try:
        return json.loads(path.read_text())
    except FileNotFoundError as exc:
        raise BuildError(f"missing file: {path}") from exc
    except json.JSONDecodeError as exc:
        raise BuildError(f"invalid JSON in {path}: {exc}") from exc


def dump_json(path: Path, value: Any) -> None:
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text(json.dumps(value, indent=2, ensure_ascii=False) + "\n")


def require(condition: bool, message: str) -> None:
    if not condition:
        raise BuildError(message)


def _is_oem_source(path: Path) -> bool:
    parts = {part.lower() for part in path.parts}
    return bool(parts & OEM_SOURCE_PARTS) or path.name.lower() in OEM_SOURCE_NAMES


def _check_hex(value: Any, label: str) -> None:
    require(isinstance(value, str) and bool(HEX64_RE.fullmatch(value)),
            f"{label} is not 64-hex sha256")
    require(set(value) != {"0"}, f"{label} is an all-zero placeholder")


def _normalise_prior_values(raw: Any, label: str) -> list[str]:
    if not isinstance(raw, list):
        raise BuildError(f"{label} is not a list")
    values: list[str] = []
    for item in raw:
        digest = item.get("sha256") if isinstance(item, dict) else item
        require(isinstance(digest, str) and bool(HEX64_RE.fullmatch(digest)),
                f"{label} has a non-sha value")
        if digest not in values:
            values.append(digest)
    return values


def _prior_for(values: list[str]) -> dict[str, Any]:
    if not values:
        return {"kind": "absent"}
    return {"kind": "any_of", "values": values}


def _load_priors(path: Path) -> tuple[dict[str, list[str]], dict[str, list[str]]]:
    if not path.is_file():
        return {}, {}
    raw = load_json(path)
    require(isinstance(raw, dict), "legacy priors are not an object")
    files = raw.get("files", {})
    package_files = raw.get("package_files", {})
    require(isinstance(files, dict) and isinstance(package_files, dict),
            "legacy priors files/package_files must be objects")
    adopt = {
        str(name): _normalise_prior_values(entries, f"legacy {name}")
        for name, entries in files.items()
    }
    package = {
        str(dest): _normalise_prior_values(entries, f"package prior {dest}")
        for dest, entries in package_files.items()
    }
    return adopt, package


def _resolve(value: Any, ctx: dict[str, Any]) -> Any:
    if isinstance(value, dict):
        return {key: _resolve(item, ctx) for key, item in value.items()}
    if isinstance(value, list):
        return [_resolve(item, ctx) for item in value]
    if not isinstance(value, str):
        return value
    match = TOKEN_RE.fullmatch(value)
    if not match:
        return value
    name, argument = match.group(1), match.group(2)
    if name == "VENDOR_DBUS_SEND_SOURCE":
        return ctx["vendor"]["source"]
    if name == "VENDOR_DBUS_SEND_SHA256":
        return ctx["vendor"]["sha256"]
    if name == "VENDOR_DBUS_SEND_SIZE":
        return ctx["vendor"]["size"]
    if name == "SHA256" and argument:
        return ctx["payload"][argument]["sha256"]
    if name == "SIZE" and argument:
        return ctx["payload"][argument]["size"]
    if name == "PRIOR" and argument:
        return _prior_for(ctx["package_priors"].get(argument, []))
    if name == "ADOPT_PRIOR" and argument:
        return {"kind": "any_of",
                "values": ctx["adopt_priors"].get(argument, [])}
    if name == "ADOPT_STATUS" and argument:
        return "ready" if ctx["adopt_priors"].get(argument) \
            else "pending-legacy-sha256-capture"
    raise BuildError(f"unknown manifest token: {value}")


def _load_vendor_pin(path: Path) -> dict[str, Any]:
    raw = load_json(path)
    pins = raw.get("files") if isinstance(raw, dict) else None
    require(isinstance(pins, dict) and pins, f"{path}: missing files map")
    source = raw.get("source") or "/usr/bin/dbus-send"
    pin = pins.get(source)
    if pin is None:
        source, pin = next(iter(pins.items()))
    require(isinstance(pin, dict), f"{path}: vendor pin is not an object")
    sha = pin.get("sha256")
    size = pin.get("size")
    mode = pin.get("mode", 0o755)
    _check_hex(sha, "vendor pin")
    require(isinstance(size, int) and size > 0, "vendor pin size is invalid")
    require(mode == 0o755, "vendor pin mode must be 0755")
    return {"source": source, "sha256": sha, "size": size, "mode": mode}


def _verify_vendor_source(pin: dict[str, Any], path: Path) -> None:
    require(path.is_file(), f"vendor source missing: {path}")
    got = (sha256_file(path), path.stat().st_size)
    want = (pin["sha256"], pin["size"])
    if got != want:
        raise BuildError(
            "vendor source does not match the pin: "
            f"got sha256={got[0]} size={got[1]}, "
            f"want sha256={want[0]} size={want[1]}"
        )


def _check_static_elf(path: Path) -> None:
    if path.read_bytes()[:4] != b"\x7fELF":
        return
    readelf = shutil.which("readelf")
    require(readelf is not None, "readelf is required for the static gate")
    for flag in ("-l", "-d"):
        output = subprocess.run([readelf, flag, str(path)],
                                capture_output=True, text=True).stdout
        require("INTERP" not in output and "NEEDED" not in output,
                f"daemon is dynamically linked: {path}")


def _stage_payload(battery_root: Path, template: dict[str, Any],
                   sources_path: Path, out: Path,
                   binary: Path | None) -> tuple[dict[str, dict[str, Any]], list[dict[str, Any]]]:
    sources = load_json(sources_path).get("payload")
    require(isinstance(sources, dict) and sources,
            f"{sources_path}: missing payload map")
    files = template.get("files")
    require(isinstance(files, list) and files, "manifest template has no files")
    if binary is None:
        binary = battery_root / "src" / "battery_daemon"
    binary = binary.resolve()
    require(binary.is_file(), f"daemon binary missing: {binary}")
    _check_static_elf(binary)

    payload_dir = out / "payload"
    if payload_dir.exists():
        shutil.rmtree(payload_dir)
    payload_dir.mkdir(parents=True)
    meta: dict[str, dict[str, Any]] = {}
    for entry in files:
        member = entry.get("payload")
        require(isinstance(member, str) and member in sources,
                f"file entry has no payload source: {member!r}")
        source = Path(sources[member])
        if member == "bin/battery_daemon":
            source = binary
        elif not source.is_absolute():
            source = battery_root / source
        source = source.resolve()
        require(not source.is_symlink() and source.is_file(),
                f"payload source is missing or a symlink: {source}")
        if _is_oem_source(source):
            raise BuildError(f"refusing to stage an OEM/vendor/build path: {source}")
        destination = payload_dir / member
        destination.parent.mkdir(parents=True, exist_ok=True)
        shutil.copyfile(source, destination)
        os.chmod(destination, int(entry.get("mode", 0o644)))
        meta[member] = {"sha256": sha256_file(destination),
                        "size": destination.stat().st_size}
        print(f"battery-package: staged {member} <- {source}")
    require(set(meta) == {str(entry["payload"]) for entry in files},
            "payload source map has unreferenced members")
    return meta, files


def _validate_manifest(manifest: dict[str, Any], payload_dir: Path) -> None:
    require(manifest.get("schema") == SCHEMA2, "manifest schema is not 2")
    require(manifest.get("id") == "battery", "manifest id is not battery")
    require(bool(ID_RE.fullmatch(str(manifest.get("id", "")))), "invalid id")
    require(manifest.get("lineage") == "scourge.battery", "invalid lineage")
    require(manifest.get("display_name") == "Battery", "invalid display name")
    require(manifest.get("class") == "app", "class is not app")
    require(manifest.get("scope") == "package", "scope is not package")
    require(manifest.get("protected") is False, "protected must be false")
    require(manifest.get("removable") is True, "removable must be true")
    require(manifest.get("requires_reboot") is False, "requires_reboot must be false")
    require(manifest.get("firmware") == ["NE_E.EUR.S5W_L.001.001.260128"],
            "firmware is not the 260128 target")
    require(manifest.get("arch") == ["x86_64"], "arch is not x86_64")
    require(manifest.get("manager_min"), "manager_min is empty")

    ui = manifest.get("ui")
    require(isinstance(ui, dict) and set(ui) == {"tiles"},
            "ui must contain only tiles (Phase 1A)")
    tiles = ui.get("tiles")
    require(isinstance(tiles, list) and len(tiles) == 1,
            "exactly one tile is required")
    tile = tiles[0]
    for key in ("tile_id", "display_name", "tile_qml", "page_qml", "icon"):
        require(bool(tile.get(key)), f"tile field {key} is missing")
    require(tile["tile_id"] == "battery", "tile_id is not battery")
    require(tile["tile_qml"].startswith(PACKAGE_PREFIXES[1]),
            "tile_qml is not an adapter component path")
    require(tile["page_qml"].startswith(PACKAGE_PREFIXES[2]),
            "page_qml is not an adapter page path")
    require(tile["icon"].startswith(PACKAGE_PREFIXES[1] + "assets/"),
            "icon is not an adapter asset path")

    rel = manifest.get("relations")
    require(isinstance(rel, dict), "relations is not an object")
    for key in ("provides", "requires", "conflicts", "replaces"):
        require(isinstance(rel.get(key), list), f"relations.{key} is not a list")
    for req in rel["requires"]:
        require(isinstance(req, dict) and req.get("name")
                and isinstance(req.get("version"), int) and req["version"] > 0,
                "requires must be {name, version:int}")
    for con in rel["conflicts"]:
        require(isinstance(con, dict) and con.get("name")
                and isinstance(con.get("version"), int) and con["version"] > 0
                and con.get("severity") in {"hard", "soft"},
                "conflicts must be {name, version:int, severity}")

    changes = manifest.get("system_changes")
    require(isinstance(changes, list) and changes, "system_changes is empty")
    vendor = [c for c in changes if isinstance(c, dict) and c.get("kind") == "vendor-copy"]
    require(len(vendor) == 1, "exactly one vendor-copy is required")
    vendor = vendor[0]
    require(set(vendor) == {"kind", "source", "destination", "sha256", "mode"},
            "vendor-copy has fields outside the Phase 1A model")
    require(vendor["source"] == "/usr/bin/dbus-send",
            "vendor-copy source is not the vendor dbus-send")
    require(vendor["destination"] == "/rw_data/battery/bin/CANService",
            "vendor-copy destination is not CANService")
    _check_hex(vendor["sha256"], "vendor-copy")
    require(vendor["mode"] == 0o755, "vendor-copy mode must be 0755")
    for change in changes:
        if change.get("kind") == "home-ui-refresh":
            require(set(change) == {"kind"},
                    "home-ui-refresh takes no fields in the model")

    payload = manifest.get("payload")
    require(isinstance(payload, list) and payload, "payload is empty")
    payload_by_path: dict[str, dict[str, Any]] = {}
    for item in payload:
        require(isinstance(item, dict), "payload entry is not an object")
        member = item.get("path")
        require(isinstance(member, str) and member not in payload_by_path,
                "payload path is invalid or duplicated")
        _check_hex(item.get("sha256"), f"payload {member}")
        require(isinstance(item.get("size"), int) and item["size"] >= 0,
                f"payload {member} size is invalid")
        require(member.lower().split("/")[-1] != "canservice",
                "vendor CANService must not be a payload member")
        payload_by_path[member] = item

    files = manifest.get("files")
    require(isinstance(files, list) and files, "files is empty")
    destinations: set[str] = set()
    file_payloads: set[str] = set()
    for entry in files:
        require(isinstance(entry, dict), "file entry is not an object")
        member = entry.get("payload")
        dest = entry.get("destination")
        require(member in payload_by_path, f"unknown payload {member!r}")
        require(isinstance(dest, str) and dest.startswith("/"),
                f"invalid destination {dest!r}")
        require(dest == OWN_UNIT or dest.startswith(PACKAGE_PREFIXES),
                f"destination outside package scope: {dest}")
        require(dest not in destinations, f"duplicate destination: {dest}")
        destinations.add(dest)
        file_payloads.add(member)
        _check_hex(entry.get("sha256"), f"file {dest}")
        require(entry["sha256"] == payload_by_path[member]["sha256"],
                f"file/payload sha mismatch: {dest}")
        require(entry["size"] == payload_by_path[member]["size"],
                f"file/payload size mismatch: {dest}")
        require(isinstance(entry.get("mode"), int)
                and not entry["mode"] & ~0o7777,
                f"invalid mode on {dest}")
        prior = entry.get("prior")
        require(isinstance(prior, dict), f"prior is not an object: {dest}")
        require(prior.get("kind") in PRIOR_KINDS,
                f"invalid prior kind on {dest}")
        if prior["kind"] == "sha256":
            _check_hex(prior.get("value"), f"prior on {dest}")
        if prior["kind"] == "any_of":
            values = prior.get("values")
            require(isinstance(values, list) and values,
                    f"any_of prior is empty: {dest}")
            for value in values:
                _check_hex(value, f"prior value on {dest}")
        if payload_dir is not None:
            path = payload_dir / member
            require(path.is_file() and not path.is_symlink(),
                    f"staged payload missing: {member}")
            require(sha256_file(path) == entry["sha256"],
                    f"staged payload hash mismatch: {member}")
    require(file_payloads == set(payload_by_path),
            "payload has unreferenced members")

    services = manifest.get("services")
    require(isinstance(services, list) and len(services) == 1,
            "exactly one service is required")
    service = services[0]
    require(service.get("unit") == "battery-daemon.service",
            "service unit is not battery-daemon.service")
    require(service.get("enable") is True, "service must be enabled")
    require(service.get("start") in {"try", "require"}, "service start is invalid")
    require(service.get("runtime_control") is False,
            "runtime_control must be false")
    require(OWN_UNIT in destinations, "unit is not installed by the package")

    data = manifest.get("data")
    require(isinstance(data, list)
            and any(item.get("path") == "/rw_data/battery" for item in data),
            "data does not declare /rw_data/battery")
    require(all(item.get("purge_on_remove") is False for item in data),
            "owner data must not be purged on remove")

    # Fresh-install profile: no adoption descriptor. The Phase 4 catalog
    # inventory lives in adopt_inventory.json and is intentionally not a
    # planner input.
    adopt = manifest.get("adopt")
    if adopt is not None:
        require(isinstance(adopt, dict)
                and set(adopt) == {"legacy_id", "inventory_path"},
                "adopt must be the single descriptor object when present")
        require(adopt["legacy_id"] != manifest["id"],
                "adopt legacy_id must differ from package id")
        require(adopt["inventory_path"].startswith("/"),
                "adopt inventory_path is not absolute")

    validation = manifest.get("validation")
    require(isinstance(validation, dict), "validation is not an object")
    require(validation.get("level") in VALIDATION_LEVELS,
            "validation level is invalid")
    require(validation.get("level") != "car-validated",
            "this package is not car-validated")
    facets = validation.get("facets")
    require(isinstance(facets, list) and facets, "validation.facets is empty")
    for facet in facets:
        require(isinstance(facet, dict) and set(facet) <= {"name", "level", "note"},
                "validation facet has invalid fields")
        require(facet.get("name") and facet.get("level") in VALIDATION_LEVELS,
                "validation facet name/level is invalid")

    if manifest.get("scope") != "system" and changes:
        print("battery-package: WARNING: the Phase 1B planner currently rejects "
              "scope=package manifests that declare system_changes "
              "('system changes require scope: system'). The fresh Battery "
              "manifest deliberately keeps the docs/25 app/package shape; see "
              "package/README.md for the blocker.")

    raw = json.dumps(manifest, sort_keys=True)
    require("{{" not in raw,
            "manifest still has an unresolved template token")


def _build_manifest(battery_root: Path, template_path: Path,
                    sources_path: Path, priors_path: Path,
                    vendor_pins_path: Path, vendor_source: Path | None,
                    binary: Path | None, out: Path,
                    version: str | None) -> dict[str, Any]:
    template = load_json(template_path)
    require(isinstance(template, dict), "manifest template is not an object")
    vendor = _load_vendor_pin(vendor_pins_path)
    if vendor_source is not None:
        _verify_vendor_source(vendor, vendor_source)
        print(f"battery-package: vendor pin verified against {vendor_source}")
    else:
        print("battery-package: vendor source not supplied; using the committed pin")
    adopt_priors, package_priors = _load_priors(priors_path)
    adopt_priors.setdefault("CANService", [vendor["sha256"]])
    payload_meta, files = _stage_payload(
        battery_root, template, sources_path, out, binary)
    payload = [
        {"path": member, "sha256": meta["sha256"], "size": meta["size"]}
        for member, meta in sorted(payload_meta.items())
    ]
    manifest = _resolve(template, {
        "payload": payload_meta,
        "adopt_priors": adopt_priors,
        "package_priors": package_priors,
        "vendor": vendor,
    })
    manifest["payload"] = payload
    if version:
        manifest["version"] = version
    _validate_manifest(manifest, out / "payload")
    return manifest


def _write_readme(out: Path, manifest: dict[str, Any],
                  vendor: dict[str, Any], key_id: str | None) -> None:
    signed = f"ed25519, key_id={key_id}" if key_id else "UNSIGNED local test bundle"
    text = f"""SCOURGE Battery package bundle
=============================

id: {manifest['id']}
version: {manifest['version']}
lineage: {manifest['lineage']}
class/scope: {manifest['class']} / {manifest['scope']}
status: WIP, offline-only. No package-manager path is car-validated.

Signature: {signed}

The bundle contains first-party daemon/QML/unit bytes only. The unit's own
/usr/bin/dbus-send is copied by the manager's vendor-copy system change after
the pin check:
  source:      {vendor['source']}
  destination: /rw_data/battery/bin/CANService
  sha256:      {vendor['sha256']}
  size:        {vendor['size']} bytes (pin verification only)

Install/review with a schema-2 manager (the current main manager implements
schema 1). The adapter QML is installed under the platform adapter paths; this
package does not patch shared HomeScreen QML. Adoption verifies known legacy
variants only and does not start the service or install adapter QML.
"""
    (out / "README.txt").write_text(text, encoding="utf-8")


def _write_adopt_inventory(out: Path, priors_path: Path,
                           vendor: dict[str, Any]) -> None:
    raw = load_json(priors_path)
    components = [
        {"name": name, "variants": variants}
        for name, variants in sorted((raw.get("files") or {}).items())
    ]
    components.append({
        "name": "CANService",
        "variants": [{
            "sha256": vendor["sha256"],
            "size": vendor["size"],
            "source": vendor["source"],
        }],
    })
    inventory = {
        "schema": 1,
        "status": "phase-4-pending",
        "legacy_id": "battery.legacy",
        "inventory_path": "/rw_data/battery",
        "components": components,
        "owner_data": ["/rw_data/battery"],
        "notes": "Rich inventory for Phase 4; the manifest carries only the "
                 "single Phase 1A adopt descriptor. The battery_daemon entry is "
                 "provisional until the released legacy payload is captured.",
    }
    dump_json(out / "adopt_inventory.json", inventory)


def _sign_with_openssl(bundle_dir: Path, key_id: str, seed_hex: str) -> str:
    try:
        seed = bytes.fromhex(seed_hex)
    except ValueError as exc:
        raise BuildError("signing seed is not hex") from exc
    require(len(seed) == 32, "signing seed must be 32 bytes")
    openssl = shutil.which("openssl")
    require(openssl is not None, "openssl is required to sign the bundle")
    with tempfile.TemporaryDirectory(prefix="battery-sign-") as tmp:
        tmp_path = Path(tmp)
        pem = tmp_path / "key.pem"
        sig = tmp_path / "manifest.sig.bin"
        pub = tmp_path / "pub.der"
        body = base64.b64encode(PKCS8_ED25519_PREFIX + seed).decode("ascii")
        lines = [body[i:i + 64] for i in range(0, len(body), 64)]
        pem.write_text("-----BEGIN " + "PRIVATE KEY-----\n"
                       + "\n".join(lines)
                       + "\n-----END " + "PRIVATE KEY-----\n")
        proc = subprocess.run([
            openssl, "pkeyutl", "-sign", "-rawin", "-inkey", str(pem),
            "-in", str(bundle_dir / "manifest.json"), "-out", str(sig),
        ], capture_output=True, text=True)
        if proc.returncode != 0:
            raise BuildError(f"openssl sign failed: {proc.stderr.strip()}")
        signature = sig.read_bytes()
        require(len(signature) == 64, "openssl returned a non-Ed25519 signature")
        dump_json(bundle_dir / "manifest.sig", {
            "alg": "ed25519",
            "key_id": key_id,
            "signature": signature.hex(),
        })
        proc = subprocess.run([
            openssl, "pkey", "-in", str(pem), "-pubout", "-outform", "DER",
            "-out", str(pub),
        ], capture_output=True, text=True)
        if proc.returncode == 0 and pub.is_file() and pub.stat().st_size >= 32:
            return pub.read_bytes()[-32:].hex()
    return ""


def _verify_signature(bundle_dir: Path, public_hex: str) -> None:
    openssl = shutil.which("openssl")
    require(openssl is not None, "openssl is required to verify the signature")
    envelope = load_json(bundle_dir / "manifest.sig")
    signature = bytes.fromhex(str(envelope.get("signature", "")))
    require(len(signature) == 64, "signature is not 64 bytes")
    spki = bytes.fromhex("302a300506032b6570032100") + bytes.fromhex(public_hex)
    with tempfile.TemporaryDirectory(prefix="battery-verify-") as tmp:
        tmp_path = Path(tmp)
        sig_path = tmp_path / "sig.bin"
        pub_path = tmp_path / "pub.der"
        sig_path.write_bytes(signature)
        pub_path.write_bytes(spki)
        proc = subprocess.run([
            openssl, "pkeyutl", "-verify", "-rawin", "-pubin",
            "-inkey", str(pub_path), "-keyform", "DER",
            "-sigfile", str(sig_path), "-in", str(bundle_dir / "manifest.json"),
        ], capture_output=True, text=True)
        if proc.returncode != 0:
            raise BuildError("bundle signature verification failed")


def _write_checksums(out: Path) -> None:
    lines: list[str] = []
    for path in sorted(out.rglob("*")):
        if not path.is_file():
            continue
        rel = path.relative_to(out).as_posix()
        if rel in ("SHA256SUMS", "manifest.sig"):
            continue
        lines.append(f"{sha256_file(path)}  {rel}")
    (out / "SHA256SUMS").write_text("\n".join(lines) + "\n")
    result = subprocess.run(["sha256sum", "-c", "SHA256SUMS"], cwd=out,
                            capture_output=True, text=True)
    if result.returncode != 0:
        raise BuildError(f"checksum verification failed:\n{result.stdout}{result.stderr}")


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--battery-root", default=str(Path(__file__).resolve().parent.parent))
    parser.add_argument("--package-root", default=str(Path(__file__).resolve().parent))
    parser.add_argument("--out", default=str(Path(__file__).resolve().parent.parent
                                             / "out" / "battery.scpkg"))
    parser.add_argument("--binary", default=None,
                        help="prebuilt battery_daemon (test/fixture)")
    parser.add_argument("--no-build", action="store_true")
    parser.add_argument("--template", default=str(Path(__file__).resolve().parent
                                                  / "manifest.template.json"))
    parser.add_argument("--payload-sources", default=str(Path(__file__).resolve().parent
                                                         / "payload_sources.json"))
    parser.add_argument("--vendor-pins", default=str(Path(__file__).resolve().parent
                                                     / "vendor_pins.json"))
    parser.add_argument("--priors", default=str(Path(__file__).resolve().parent
                                                / "legacy_priors.json"))
    parser.add_argument("--vendor-source", default=None)
    parser.add_argument("--version", default=None)
    parser.add_argument("--seed-hex", default=os.environ.get("SCOURGE_SIGNING_KEY"))
    parser.add_argument("--key-id", default=os.environ.get("SCOURGE_KEY_ID"))
    parser.add_argument("--unsigned", action="store_true")
    parser.add_argument("--manifest-only", action="store_true")
    parser.add_argument("--force", action="store_true")
    args = parser.parse_args(argv)

    battery_root = Path(args.battery_root).resolve()
    out = Path(args.out).resolve()
    require(battery_root.is_dir(), f"battery root missing: {battery_root}")
    if out.exists():
        if not args.force:
            raise BuildError(f"output exists: {out} (use --force)")
        shutil.rmtree(out) if out.is_dir() else out.unlink()
    out.mkdir(parents=True)

    binary = Path(args.binary).resolve() if args.binary else None
    if binary is None:
        binary = battery_root / "src" / "battery_daemon"
        if not args.no_build:
            proc = subprocess.run(["make", "-C", str(battery_root / "src")],
                                  capture_output=True, text=True)
            if proc.returncode != 0:
                raise BuildError(f"daemon build failed:\n{proc.stdout}{proc.stderr}")
    require(binary.is_file(), f"daemon binary missing: {binary} (use --binary)")
    _check_static_elf(binary)

    manifest = _build_manifest(
        battery_root=battery_root,
        template_path=Path(args.template),
        sources_path=Path(args.payload_sources),
        priors_path=Path(args.priors),
        vendor_pins_path=Path(args.vendor_pins),
        vendor_source=Path(args.vendor_source).resolve() if args.vendor_source else None,
        binary=binary,
        out=out,
        version=args.version,
    )
    dump_json(out / "manifest.json", manifest)
    vendor = _load_vendor_pin(Path(args.vendor_pins))
    _write_adopt_inventory(out, Path(args.priors), vendor)
    print(f"battery-package: manifest written: {out / 'manifest.json'}")

    if args.manifest_only:
        print(json.dumps({"out": str(out), "signed": False,
                          "manifest": str(out / "manifest.json")}, indent=2))
        return 0

    if args.unsigned:
        (out / "manifest.sig").unlink(missing_ok=True)
        print("battery-package: WARNING: unsigned local test bundle")
        _write_readme(out, manifest, vendor, None)
    else:
        require(bool(args.seed_hex) and bool(args.key_id),
                "--seed-hex and --key-id are required for a signed bundle")
        public = _sign_with_openssl(out, args.key_id, args.seed_hex)
        _write_readme(out, manifest, vendor, args.key_id)
        if public:
            _verify_signature(out, public)
            print(f"battery-package: signature verified; public_key={public}")
    _write_checksums(out)
    print(json.dumps({
        "out": str(out),
        "version": manifest["version"],
        "signed": not args.unsigned,
        "key_id": args.key_id if not args.unsigned else None,
        "payload_members": len(manifest["payload"]),
        "system_changes": [c.get("kind") for c in manifest["system_changes"]],
    }, indent=2))
    return 0


if __name__ == "__main__":
    try:
        raise SystemExit(main())
    except BuildError as exc:
        print(f"battery-package: ERROR: {exc}", file=sys.stderr)
        raise SystemExit(1)
