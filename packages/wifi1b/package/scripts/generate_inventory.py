#!/usr/bin/env python3
# SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
# SPDX-License-Identifier: AGPL-3.0-only
"""Render the Wifi1b adoption inventory.

`@AUTO_*@` values are hashes of the frozen legacy artifacts shipped in this
repository. `__PRIOR_*__` values are compiler/build-dependent and must come
from the owner's installed Wifi1b capture. The generator never invents a
hash: unresolved placeholders remain visible and `--strict` fails.
"""
from __future__ import annotations

import argparse
import hashlib
import json
import sys
from pathlib import Path

AUTO = {
    "LEGACY_UNIT": "artifacts/systemd/wifi1b-daemon.service",
    "LEGACY_MDNS_DROPIN": "artifacts/systemd/60-wifi1b-foreground.conf",
    "LEGACY_CONNMAN_DROPIN": "artifacts/systemd/60-connman-nodevice.conf",
    "LEGACY_QML_PAGE": "artifacts/qml/AppHomeScreen/qml_eco3.0/HomeScreen/Wifi1bPage.qml",
    "LEGACY_QML_TILE": "artifacts/qml/AppHomeScreen/qml_eco3.0/component/Wifi1bTile.qml",
    "LEGACY_QML_SWITCH": "artifacts/qml/AppHomeScreen/qml_eco3.0/component/Wifi1bSwitch.qml",
    "LEGACY_QML_BUTTON": "artifacts/qml/AppHomeScreen/qml_eco3.0/component/Wifi1bButton.qml",
}


def sha256(path: Path) -> str:
    digest = hashlib.sha256()
    with path.open("rb") as handle:
        for chunk in iter(lambda: handle.read(1024 * 1024), b""):
            digest.update(chunk)
    return digest.hexdigest()


def prior_values(value: object) -> list[str]:
    if isinstance(value, str):
        return [value]
    if isinstance(value, list) and all(isinstance(v, str) for v in value):
        return list(value)
    raise SystemExit("prior map values must be a hex string or a list of strings")


def resolve_spec(spec: str, legacy_root: Path, priors: dict[str, list[str]],
                 unresolved: list[str]) -> str:
    values: list[str] = []
    for raw in spec.split(","):
        raw = raw.strip()
        if not raw:
            continue
        if raw.startswith("@AUTO_") and raw.endswith("@"):
            key = raw[len("@AUTO_"):-1]
            rel = AUTO.get(key)
            if rel is None:
                raise SystemExit(f"unknown auto inventory key: {key}")
            path = legacy_root / rel
            if not path.is_file():
                raise SystemExit(f"legacy artifact missing for {key}: {path}")
            values.append(sha256(path))
        elif raw.startswith("__PRIOR_") and raw.endswith("__"):
            key = raw[len("__PRIOR_"):-2]
            found = priors.get(key)
            if not found:
                unresolved.append(key)
                values.append(raw)
            else:
                values.extend(found)
        else:
            values.append(raw)
    return ",".join(values)


def render(template: Path, legacy_root: Path, priors: dict[str, list[str]],
           out: Path) -> dict[str, object]:
    unresolved: list[str] = []
    rows = []
    for line in template.read_text(encoding="utf-8").splitlines():
        if not line or line.startswith("#"):
            rows.append(line)
            continue
        cols = line.split("\t")
        if len(cols) < 4:
            raise SystemExit(f"inventory row has too few columns: {line!r}")
        kind, path, spec = cols[0], cols[1], cols[2]
        if kind == "managed":
            cols[2] = resolve_spec(spec, legacy_root, priors, unresolved)
        rows.append("\t".join(cols))
    out.parent.mkdir(parents=True, exist_ok=True)
    out.write_text("\n".join(rows) + "\n", encoding="utf-8")
    return {
        "out": str(out),
        "unresolved": sorted(set(unresolved)),
        "priors": sorted(priors),
    }


def main() -> int:
    pkg = Path(__file__).resolve().parents[1]
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--template", type=Path,
                        default=pkg / "inventory/wifi1b.inventory.tsv")
    parser.add_argument("--legacy-root", type=Path, default=pkg.parent)
    parser.add_argument("--prior-map", type=Path)
    parser.add_argument("--out", type=Path, required=True)
    parser.add_argument("--strict", action="store_true")
    args = parser.parse_args()
    priors: dict[str, list[str]] = {}
    if args.prior_map:
        raw = json.loads(args.prior_map.read_text(encoding="utf-8"))
        priors = {str(k): prior_values(v) for k, v in raw.items()}
    report = render(args.template, args.legacy_root, priors, args.out)
    print(json.dumps(report, indent=2, sort_keys=True))
    if args.strict and report["unresolved"]:
        print("error: unresolved prior inventory entries: " +
              ", ".join(report["unresolved"]), file=sys.stderr)
        return 1
    return 0


if __name__ == "__main__":
    sys.exit(main())
