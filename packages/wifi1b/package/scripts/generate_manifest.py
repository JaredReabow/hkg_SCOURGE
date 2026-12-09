#!/usr/bin/env python3
# SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
# SPDX-License-Identifier: AGPL-3.0-only
"""Generate the schema-2 `wifi` manifest from the assembled payload.

The manifest template carries package semantics; this script adds exact
payload/file SHA-256 and size values and resolves `prior.any_of` from a
captured Wifi1b inventory.  It never invents a shipping prior: `--profile
fresh` emits `prior: absent`; `--profile migrate` requires `--prior-map`;
`--test-priors` is an explicit offline-test mode recorded in the report.
"""
from __future__ import annotations

import argparse
import hashlib
import json
import sys
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
import validate_manifest  # noqa: E402
from generate_inventory import AUTO, sha256 as legacy_sha256  # noqa: E402

LEGACY_CONNMAN = "artifacts/systemd/60-connman-nodevice.conf"
PRIOR_KEYS = {
    "__PRIOR_WIFI_DAEMON__": "WIFI1B_DAEMON",
    "__PRIOR_WIFI_DROPBEAR__": "WIFI1B_DROPBEAR",
    "__OPTIONAL_PRIOR_CONNMAN_DROPIN_V21__": "CONNMAN_DROPIN_V21",
}


def sha256(path: Path) -> str:
    digest = hashlib.sha256()
    with path.open("rb") as handle:
        for chunk in iter(lambda: handle.read(1024 * 1024), b""):
            digest.update(chunk)
    return digest.hexdigest()


def normalise_prior(value: object) -> list[str]:
    if isinstance(value, str):
        value = [value]
    if not isinstance(value, list) or not value:
        raise SystemExit("prior map values must be a hash string or non-empty list")
    result = []
    for item in value:
        if not isinstance(item, str) or len(item) != 64 or \
                any(c not in "0123456789abcdef" for c in item.lower()):
            raise SystemExit(f"invalid prior sha256: {item!r}")
        result.append(item.lower())
    return result


def load_prior_map(path: Path | None) -> dict[str, list[str]]:
    if path is None:
        return {}
    raw = json.loads(path.read_text(encoding="utf-8"))
    if not isinstance(raw, dict):
        raise SystemExit("prior map must be a JSON object")
    return {str(key): normalise_prior(value) for key, value in raw.items()}


def prior_from_inventory(path: Path) -> dict[str, list[str]]:
    mapping = {
        "/rw_data/wifi1b/wifi1b_daemon": "WIFI1B_DAEMON",
        "/rw_data/wifi1b/bin/wifi1b_qmlpatch": "WIFI1B_QMLPATCH",
        "/rw_data/wifi1b/bin/dropbearmulti": "WIFI1B_DROPBEAR",
        "/etc/systemd/system/connman.service.d/60-scourge-nodevice.conf":
            "CONNMAN_DROPIN_V21",
    }
    result: dict[str, list[str]] = {}
    for line in path.read_text(encoding="utf-8").splitlines():
        if not line or line.startswith("#"):
            continue
        fields = line.split("\t")
        if len(fields) < 3 or fields[0] != "managed":
            continue
        key = mapping.get(fields[1])
        if key is None:
            continue
        values = []
        for value in fields[2].split(","):
            value = value.strip()
            if len(value) != 64 or any(c not in "0123456789abcdef" for c in value.lower()):
                raise SystemExit(f"inventory has an unresolved/unsupported hash: {fields[1]}")
            values.append(value.lower())
        result[key] = values
    return result


def resolve_prior(spec: object, profile: str, priors: dict[str, list[str]],
                  legacy_root: Path, test_priors: bool,
                  test_values: dict[str, str]) -> dict:
    if profile == "fresh":
        return {"kind": "absent"}
    if not isinstance(spec, dict):
        raise SystemExit("files.json prior entry must be an object")
    kind = spec.get("kind")
    if kind == "absent":
        return {"kind": "absent"}
    if kind != "any_of":
        raise SystemExit(f"unsupported prior kind in files.json: {kind!r}")
    values: list[str] = []
    unresolved: list[str] = []
    for token in spec.get("values", []):
        if token == "@LEGACY_CONNMAN_DROPIN_SHA256@":
            values.append(sha256(legacy_root / LEGACY_CONNMAN))
            continue
        key = PRIOR_KEYS.get(token)
        if key is None:
            raise SystemExit(f"unknown prior token: {token}")
        optional = token.startswith("__OPTIONAL_")
        if key in priors:
            values.extend(priors[key])
        elif optional:
            continue
        elif test_priors:
            values.append(test_values[key])
        else:
            unresolved.append(key)
    if unresolved:
        raise SystemExit("unresolved prior values (capture Wifi1b first): " +
                         ", ".join(sorted(set(unresolved))))
    deduped = list(dict.fromkeys(value.lower() for value in values))
    return {"kind": "any_of", "values": deduped} if deduped else {"kind": "absent"}


def substitute_legacy_hashes(value: object, legacy_root: Path) -> object:
    if isinstance(value, dict):
        return {key: substitute_legacy_hashes(item, legacy_root)
                for key, item in value.items()}
    if isinstance(value, list):
        return [substitute_legacy_hashes(item, legacy_root) for item in value]
    if value == "@LEGACY_CONNMAN_DROPIN_SHA256@":
        source = legacy_root / AUTO["LEGACY_CONNMAN_DROPIN"]
        return legacy_sha256(source)
    return value


def substitute_payload_hashes(value: object, payload: dict[str, dict]) -> object:
    if isinstance(value, dict):
        return {key: substitute_payload_hashes(item, payload)
                for key, item in value.items()}
    if isinstance(value, list):
        return [substitute_payload_hashes(item, payload) for item in value]
    if isinstance(value, str) and value.startswith("@PAYLOAD_SHA256:") and value.endswith("@"):
        member = value[len("@PAYLOAD_SHA256:"):-1]
        if member not in payload:
            raise SystemExit(f"system change references missing payload: {member}")
        return payload[member]["sha256"]
    return value


def collect_payload(payload: Path) -> dict[str, dict]:
    result = {}
    for path in sorted(payload.rglob("*")):
        if not path.is_file():
            continue
        rel = path.relative_to(payload).as_posix()
        result[rel] = {"path": rel, "sha256": sha256(path), "size": path.stat().st_size}
    return result


def main() -> int:
    pkg = Path(__file__).resolve().parents[1]
    ap = argparse.ArgumentParser(description=__doc__)
    ap.add_argument("--template", type=Path, default=pkg / "manifest.template.json")
    ap.add_argument("--files-spec", type=Path, default=pkg / "files.json")
    ap.add_argument("--payload", type=Path, required=True)
    ap.add_argument("--out", type=Path, required=True)
    ap.add_argument("--profile", choices=("fresh", "migrate"), default="fresh")
    ap.add_argument("--prior-map", type=Path)
    ap.add_argument("--inventory", type=Path,
                    help="rendered Wifi1b TSV inventory used for priors")
    ap.add_argument("--legacy-root", type=Path, default=pkg.parent)
    ap.add_argument("--test-priors", action="store_true")
    args = ap.parse_args()
    priors = load_prior_map(args.prior_map)
    if args.inventory:
        for key, value in prior_from_inventory(args.inventory).items():
            priors.setdefault(key, value)
    if args.profile == "migrate" and not priors and not args.test_priors:
        raise SystemExit("migrate profile requires --prior-map/--inventory (or explicit --test-priors)")
    test_values = {
        key: hashlib.sha256(("TEST-ONLY-PRIOR:" + key).encode()).hexdigest()
        for key in PRIOR_KEYS.values() if not key.startswith("CONNMAN")
    }
    template = json.loads(args.template.read_text(encoding="utf-8"))
    files_spec = json.loads(args.files_spec.read_text(encoding="utf-8"))
    payload = collect_payload(args.payload)
    files = []
    for spec in files_spec["files"]:
        member = spec["payload"]
        if member not in payload:
            if spec.get("optional"):
                continue
            raise SystemExit(f"payload member is missing: {member}")
        prior = resolve_prior(spec.get("prior"), args.profile, priors,
                              args.legacy_root, args.test_priors, test_values)
        files.append({
            "payload": member,
            "destination": spec["destination"],
            "sha256": payload[member]["sha256"],
            "size": payload[member]["size"],
            "mode": int(spec.get("mode", 0o644)),
            "prior": prior,
        })
    manifest = dict(template)
    if args.profile == "fresh":
        # A fresh install has no legacy identity to adopt or replace. The
        # migration-only fields stay in the template and in the migrate
        # profile; they must not make a no-legacy install unplannable.
        manifest.pop("adopt", None)
        if isinstance(manifest.get("relations"), dict):
            manifest["relations"].pop("replaces", None)
        manifest["system_changes"] = [
            change for change in manifest.get("system_changes", [])
            if change.get("kind") != "wifi-namespace-migrate"
        ]
    manifest["payload"] = [payload[key] for key in sorted(payload)]
    manifest["files"] = files
    manifest = substitute_payload_hashes(manifest, payload)
    manifest = substitute_legacy_hashes(manifest, args.legacy_root)
    errors = validate_manifest.validate(manifest)
    if errors:
        for error in errors:
            print(f"FAIL: {error}", file=sys.stderr)
        return 1
    text = json.dumps(manifest, indent=2, sort_keys=True) + "\n"
    args.out.parent.mkdir(parents=True, exist_ok=True)
    args.out.write_text(text, encoding="utf-8")
    report = {
        "profile": args.profile,
        "test_only_priors": bool(args.test_priors),
        "payload_files": len(payload),
        "installed_files": len(files),
        "manifest_sha256": hashlib.sha256(text.encode()).hexdigest(),
    }
    print(json.dumps(report, indent=2, sort_keys=True))
    return 0


if __name__ == "__main__":
    sys.exit(main())
