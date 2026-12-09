#!/usr/bin/env python3
# SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
# SPDX-License-Identifier: AGPL-3.0-only
"""Render the manager's legacy adoption catalog for Wifi1b.

The catalog is owner-installed at $SCOURGE_ROOT/legacy_catalog.json before
`scourge-pkg adopt wifi1b --approve`. All managed hashes come from the same
captured inventory as the migration bundle; no hash is invented here.

The legacy catalog schema has no account field. Account rows are therefore
kept in the package inventory and verified by wifi-namespace-migrate@1 from
the live /etc/passwd and /etc/shadow files (exact wifi1b:x:0:0:... UID/GID 0
line; every existing account file must carry its wifi1b entry).
"""
from __future__ import annotations

import argparse
import json
import sys
from pathlib import Path


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--inventory", type=Path, required=True)
    parser.add_argument("--out", type=Path, required=True)
    parser.add_argument("--version", default="1.0.0")
    args = parser.parse_args()
    managed = []
    for line in args.inventory.read_text(encoding="utf-8").splitlines():
        if not line or line.startswith("#"):
            continue
        fields = line.split("\t")
        if len(fields) < 3 or fields[0] != "managed":
            continue
        path, spec = fields[1], fields[2]
        if "__" in spec or "@" in spec:
            raise SystemExit(f"unresolved managed hash in inventory: {path}")
        hashes = [h.strip() for h in spec.split(",") if h.strip()]
        if not hashes or any(len(h) != 64 for h in hashes):
            raise SystemExit(f"invalid managed hashes for {path}")
        managed.append({"path": path, "any_of": hashes})
    if not managed:
        raise SystemExit("inventory has no managed entries")
    catalog = {
        "schema": 1,
        "packages": [{
            "legacy_id": "wifi1b",
            "package": "wifi1b",
            "version": args.version,
            "lineage": "scourge.wifi1b",
            "display_name": "Wifi1b",
            "inventory_path": "/rw_data/wifi1b",
            # The owner-data prefix also authorises unknown files under the
            # Wifi1b data directory; managed entries above stay hash-gated.
            "owner_data": ["/rw_data/wifi1b"],
            "service": "wifi1b-daemon.service",
            "managed": managed,
        }],
    }
    args.out.parent.mkdir(parents=True, exist_ok=True)
    args.out.write_text(json.dumps(catalog, indent=2, sort_keys=True) + "\n",
                        encoding="utf-8")
    print(json.dumps({"out": str(args.out), "managed": len(managed)}))
    return 0


if __name__ == "__main__":
    sys.exit(main())
