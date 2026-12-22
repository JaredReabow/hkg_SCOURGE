#!/usr/bin/env python3
# SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
# SPDX-License-Identifier: AGPL-3.0-only
"""Generate config/update_gates.json from the authoritative patch tables.

TARGET: Ioniq 5 Gen5W_L (Linux), firmware NE_E.EUR.S5W_L.001.001.260128 (EU).

The updater/launcher stubs already have one source of truth for their offsets,
expected bytes and stock/patched hashes: payload/patch_validators.py.  The
SMACK/DeSMACK replacements live in scripts/03b_patch_smack.py.  This tool joins
them into a machine-readable gate table consumed by the on-unit manager.  It
must never invent a hash: the SMACK stock hash is recorded only from the
owner's own stock tar, or left null and the manager refuses to patch it.

Usage:
  tools/gen_update_gates.py [--stock-tar work/stock-plain.tar.gz]
                            [--out config/update_gates.json]

Building an image or the sigfree package from an owner's firmware should pass
--stock-tar so the DeSMACK facet is provisioned.  Without it the generated
table still covers the eleven binary stubs and marks the SMACK facet
"record-at-build".
"""
import argparse
import hashlib
import importlib.util
import json
import os
from pathlib import Path
import re
import subprocess
import sys
import tempfile

ROOT = Path(__file__).resolve().parents[1]
PATCH_VALIDATORS = ROOT / "payload" / "patch_validators.py"
SMACK_PATCHER = ROOT / "scripts" / "03b_patch_smack.py"
LOCKS = ROOT / "config" / "firmware_locks.env"

FIRMWARE = "NE_E.EUR.S5W_L.001.001.260128"
BINARY_ORDER = ("launcher", "appupgrade", "scomo", "dmclient")
BINARY_PATHS = {
    "launcher": "/app/bin/AppLauncher",
    "appupgrade": "/app/bin/AppUpgrade",
    "scomo": "/app/bin/AppScomoDM",
    "dmclient": "/app/bin/AppDMClient",
}
LOCK_PREFIX = {
    "launcher": "APPLAUNCHER",
    "appupgrade": "APPUPGRADE",
    "scomo": "APPSCOMODM",
    "dmclient": "APPDMCLIENT",
}


def load_module(path, name):
    spec = importlib.util.spec_from_file_location(name, path)
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module


def read_locks(path):
    values = {}
    for line in path.read_text(encoding="utf-8").splitlines():
        line = line.strip()
        if not line or line.startswith("#") or "=" not in line:
            continue
        key, value = line.split("=", 1)
        values[key.strip()] = value.strip().strip('"')
    return values


def sha256_file(path):
    h = hashlib.sha256()
    with open(path, "rb") as f:
        for chunk in iter(lambda: f.read(1024 * 1024), b""):
            h.update(chunk)
    return h.hexdigest()


def stock_smack(stock_tar):
    """Return (sha256, text) of ./etc/smack_setup.sh from the owner's tar."""
    try:
        text = subprocess.check_output(
            ["tar", "-xOzf", str(stock_tar), "./etc/smack_setup.sh"], text=True)
    except (subprocess.CalledProcessError, OSError) as exc:
        raise SystemExit("cannot read ./etc/smack_setup.sh from %s: %s" %
                         (stock_tar, exc))
    digest = hashlib.sha256(text.encode("utf-8")).hexdigest()
    return digest, text


def build(stock_tar=None):
    pv = load_module(PATCH_VALIDATORS, "scourge_patch_validators")
    sp = load_module(SMACK_PATCHER, "scourge_smack_patcher")
    locks = read_locks(LOCKS)

    binaries = []
    for kind in BINARY_ORDER:
        size, patches, stub, label, stock_sha, patched_sha = pv.KINDS[kind]
        prefix = LOCK_PREFIX[kind]
        # The lock file is the shipping pin; the Python table is the build
        # table.  A disagreement is a stop, never a silent pick.
        pinned_size = int(locks.get(prefix + "_SIZE", size))
        pinned_stock = locks.get(prefix + "_STOCK_SHA256", stock_sha)
        pinned_patched = locks.get(prefix + "_PATCHED_SHA256", patched_sha)
        if (pinned_size, pinned_stock, pinned_patched) != (size, stock_sha, patched_sha):
            raise SystemExit(
                "%s: patch_validators.py and firmware_locks.env disagree" % label)
        binaries.append({
            "kind": kind,
            "label": label,
            "path": BINARY_PATHS[kind],
            "size": size,
            "stock_sha256": stock_sha,
            "patched_sha256": patched_sha,
            "stub_hex": stub.hex(),
            "patches": [
                {"name": name, "offset": offset, "expect_hex": expect.hex()}
                for name, offset, expect in patches
            ],
        })

    smack = {
        "script": "/etc/smack_setup.sh",
        "flag": "/etc/smack_permissive",
        "flag_text": sp.FLAG_TEXT,
        "stock_sha256": None,
        "provisioned": False,
        "replacements": [
            {"label": label, "old": old, "new": new}
            for label, old, new in sp.REPLACEMENTS
        ],
    }
    if stock_tar is not None:
        digest, text = stock_smack(stock_tar)
        for replacement in smack["replacements"]:
            if text.count(replacement["old"]) != 1:
                raise SystemExit(
                    "SMACK anchor %r does not occur exactly once in the stock script" %
                    replacement["label"])
        smack["stock_sha256"] = digest
        smack["provisioned"] = True

    return {
        "schema": 1,
        "firmware": FIRMWARE,
        "generated_by": "tools/gen_update_gates.py",
        "binary_order": list(BINARY_ORDER),
        "binaries": binaries,
        "smack_permissive": smack,
        "limits": {
            "max_payload_file_bytes": 64 * 1024 * 1024,
            "max_total_backup_bytes": 32 * 1024 * 1024,
            "free_space_margin_bytes": 8 * 1024 * 1024,
        },
    }


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--stock-tar", type=Path,
                    help="owner's decrypted stock rootfs tar (for the SMACK hash)")
    ap.add_argument("--out", type=Path,
                    default=ROOT / "config" / "update_gates.json")
    args = ap.parse_args()
    if args.out.exists():
        # Never overwrite a table that was generated from an owner's tar with
        # a null-SMACK table by accident.
        try:
            old = json.loads(args.out.read_text(encoding="utf-8"))
        except (OSError, ValueError):
            old = {}
        if old.get("smack_permissive", {}).get("provisioned") and args.stock_tar is None:
            raise SystemExit(
                "refusing to replace a provisioned update_gates.json; pass --stock-tar")
    table = build(args.stock_tar)
    args.out.parent.mkdir(parents=True, exist_ok=True)
    fd, tmp = tempfile.mkstemp(prefix=args.out.name + ".", dir=str(args.out.parent))
    try:
        with os.fdopen(fd, "w", encoding="utf-8") as f:
            json.dump(table, f, indent=2, sort_keys=False)
            f.write("\n")
        os.replace(tmp, args.out)
    except BaseException:
        try:
            os.unlink(tmp)
        except OSError:
            pass
        raise
    print("%s: %d binaries, SMACK %s" % (
        args.out,
        len(table["binaries"]),
        "provisioned" if table["smack_permissive"]["provisioned"] else "record-at-build",
    ))
    return 0


if __name__ == "__main__":
    sys.exit(main())
