#!/usr/bin/env python3
# SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
# SPDX-License-Identifier: AGPL-3.0-only
"""Render the manager's legacy adoption catalog for Wifi1b (schema 2).

Schema 2 replaces per-file `any_of` hash lists with one complete captured set:
every declared file is matched by exact sha256/size/mode, and the only file
A1 adoption takes outside `/rw_data/wifi1b` is the package's own exact
`/etc/systemd/system/wifi1b-daemon.service`.

So this generator classifies every `managed` inventory row instead of copying
it, and it never invents a hash, a size or a mode:

* **A1** — a row under `/rw_data/wifi1b`, or the exact legacy unit path, that
  carries one concrete sha256, a size and a mode. These become the set's
  `files`/`external_files`.
* **A2** — host QML under `/app`, a systemd unit drop-in (`.d/*.conf`), and a
  `generated` icon. These are A2 `migrate` material, never A1 adoption, and
  they are reported with that reason and left out.
* **blocked** — an A1 row without one concrete sha256 (an unresolved
  `__PRIOR_*__`/`@AUTO_*@` placeholder or an `any_of` list) or without a size
  (the captured inventory has the optional sixth column). The set is then
  `capture-pending`, which `adopt` refuses by design.

The set is written only when at least one A1 row is pinnable. An inventory
whose A1 rows are all unpinnable produces no catalog at all (`"catalog": null`
in the report) instead of a document that only looks adoptable.

`set_source` is `legacy-installer:<sha256 of the captured inventory>`: the pin
identifies the captured inventory document this set was rendered from, which
is what the owner can reproduce.
"""
from __future__ import annotations

import argparse
import hashlib
import json
import sys
from pathlib import Path

# The one external file A1 may adopt is the package's own unit; the same name
# is the catalog's `service`, so the manager's cross-check passes.
SERVICE_UNIT = "wifi1b-daemon.service"
SYSTEMD_DIR = "/etc/systemd/system/"
INVENTORY_ROOT = "/rw_data/wifi1b"
SET_ID = "wifi1b-a1"


def sha256_file(path: Path) -> str:
    digest = hashlib.sha256()
    with path.open("rb") as handle:
        for chunk in iter(lambda: handle.read(1024 * 1024), b""):
            digest.update(chunk)
    return digest.hexdigest()


def classify(path: str) -> str | None:
    """Return the A2 reason for a path A1 never adopts, else None."""
    if path.startswith("/app/"):
        return "host QML under /app is A2 `migrate`, never A1 adoption"
    if path.startswith(SYSTEMD_DIR):
        name = path[len(SYSTEMD_DIR):]
        if "/" in name:
            return "a systemd unit drop-in is A2 `migrate`, never A1 adoption"
        if name != SERVICE_UNIT:
            return f"only {SERVICE_UNIT} is the legacy package's own unit"
        return None
    if path != INVENTORY_ROOT and not path.startswith(INVENTORY_ROOT + "/"):
        return "outside the /rw_data/wifi1b inventory; A1 adopts only the inventory and the package unit"
    return None


def parse_size(raw: str | None) -> int | None:
    if raw is None or not raw.strip().isdigit():
        return None
    return int(raw.strip())


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--inventory", type=Path, required=True)
    parser.add_argument("--out", type=Path, required=True)
    parser.add_argument("--version", default="1.0.0")
    args = parser.parse_args()

    files: list[dict[str, object]] = []
    external: list[dict[str, object]] = []
    excluded: list[dict[str, str]] = []
    blocking: list[dict[str, str]] = []

    for line in args.inventory.read_text(encoding="utf-8").splitlines():
        if not line or line.startswith("#"):
            continue
        cols = line.split("\t")
        if len(cols) < 4:
            raise SystemExit(f"inventory row has too few columns: {line!r}")
        kind, path, spec, mode = cols[0], cols[1], cols[2], cols[3]
        size = parse_size(cols[5] if len(cols) > 5 else None)
        if kind != "managed":
            if kind == "generated":
                excluded.append({
                    "path": path,
                    "reason": "generated product file; not hash-gated, A2 `migrate`",
                })
            elif kind == "account":
                excluded.append({
                    "path": path,
                    "reason": "account rows are verified by the A2 migration driver, not A1 adoption",
                })
            continue
        reason = classify(path)
        if reason is not None:
            excluded.append({"path": path, "reason": reason})
            continue
        if "__" in spec or "@" in spec:
            blocking.append({"path": path, "reason": "unresolved inventory placeholder"})
            continue
        hashes = [value.strip() for value in spec.split(",") if value.strip()]
        if len(hashes) != 1 or len(hashes[0]) != 64:
            blocking.append({
                "path": path,
                "reason": "schema 2 needs exactly one sha256, not an any_of list",
            })
            continue
        if size is None:
            blocking.append({
                "path": path,
                "reason": "the captured inventory has no size column for this row",
            })
            continue
        if not mode.strip().isdigit():
            blocking.append({"path": path, "reason": f"mode {mode!r} is not octal"})
            continue
        entry = {
            "path": path,
            "sha256": hashes[0].lower(),
            "size": size,
            "mode": int(mode, 8),
        }
        if path.startswith(SYSTEMD_DIR):
            external.append(entry)
        else:
            files.append(entry)

    report: dict[str, object] = {
        "out": str(args.out),
        "set_id": SET_ID,
        "a1_files": [entry["path"] for entry in files + external],
        "excluded": excluded,
        "blocking": blocking,
    }
    if not files and not external:
        report["catalog"] = None
        report["capture_status"] = "not-representable"
        report["note"] = (
            "no A1-adoptable row is pinnable: every /rw_data/wifi1b row still "
            "needs one concrete sha256 plus the size column. /app QML and the "
            "unit drop-ins are A2 `migrate` only, so no catalog is written."
        )
        print(json.dumps(report, indent=2, sort_keys=True))
        return 0
    if not files:
        # A catalog needs a complete file list inside the inventory; an
        # external-only set would adopt nothing.
        report["catalog"] = None
        report["capture_status"] = "not-representable"
        report["note"] = (
            "the inventory declares no pinnable /rw_data/wifi1b file, so there "
            "is no complete set to adopt; no catalog is written."
        )
        print(json.dumps(report, indent=2, sort_keys=True))
        return 0

    capture_status = "captured" if not blocking else "capture-pending"
    catalog = {
        "schema": 2,
        "packages": [{
            "legacy_id": "wifi1b",
            "package": "wifi1b",
            "version": args.version,
            "lineage": "scourge.wifi1b",
            "display_name": "Wifi1b",
            "inventory_path": INVENTORY_ROOT,
            "service": SERVICE_UNIT,
            "service_probe": None,
            "sets": [{
                "set_id": SET_ID,
                "set_source": f"legacy-installer:{sha256_file(args.inventory)}",
                "capture_status": capture_status,
                "files": files,
                "external_files": external,
                "owner_links": [],
                "owner_data": [INVENTORY_ROOT],
                "accounts": [],
            }],
            "host_variants": [],
            "restore_source": f"{INVENTORY_ROOT}/backup/latest",
            "migration": {},
            "provides": [],
        }],
    }
    args.out.parent.mkdir(parents=True, exist_ok=True)
    args.out.write_text(json.dumps(catalog, indent=2, sort_keys=True) + "\n",
                        encoding="utf-8")
    report["catalog"] = str(args.out)
    report["capture_status"] = capture_status
    report["note"] = (
        "the set is adoptable" if capture_status == "captured" else
        "capture-pending: `scourge-pkg adopt wifi1b` refuses until every A1 "
        "row is pinned with an exact sha256, size and mode"
    )
    print(json.dumps(report, indent=2, sort_keys=True))
    if capture_status != "captured":
        print(f"note: {report['note']}", file=sys.stderr)
    return 0


if __name__ == "__main__":
    sys.exit(main())
