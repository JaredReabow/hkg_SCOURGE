#!/usr/bin/env python3
# SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
# SPDX-License-Identifier: AGPL-3.0-only
"""Release inventory for a clean-image build (`clean.json`).

The inventory lists every file the release ships, each with its sha256 and
size. It is written by the build (after the packages and, unless skipped,
the USB image exist) and verified by `scripts/09_preflight.sh` before
anything is deployed. Verification fails on:

  * a shipped root that is absent,
  * a listed artifact that is missing, resized or rehashed,
  * a file under a shipped root that the inventory does not list.

Shipped roots are `stage1.te2`, `package_second/` and `package_wrapper/`;
`usb.img` and `regions.json` join them unless the USB image was skipped
(`--skip-usb`, set by the build from `SCOURGE_SKIP_USB_IMAGE=1`).

Exit codes: 0 = ok, 1 = findings, 2 = usage/environment error.
"""

from __future__ import annotations

import argparse
import hashlib
import json
import os
import sys
from pathlib import Path
from typing import Any

REPO = Path(__file__).resolve().parents[1]
SCHEMA_VERSION = 1
ALWAYS_ROOTS = ("stage1.te2", "package_second", "package_wrapper")
USB_ROOTS = ("usb.img", "regions.json")


def firmware_id() -> str:
    """The firmware identity the release was built from (firmware_locks.env)."""
    locks = REPO / "config" / "firmware_locks.env"
    for line in locks.read_text().splitlines():
        if line.startswith("SCOURGE_FIRMWARE_ID="):
            return line.partition("=")[2].strip().strip('"')
    raise SystemExit(f"build_release_inventory: no SCOURGE_FIRMWARE_ID in {locks}")


def sha256_file(path: Path) -> str:
    digest = hashlib.sha256()
    with open(path, "rb") as handle:
        for chunk in iter(lambda: handle.read(4 * 1024 * 1024), b""):
            digest.update(chunk)
    return digest.hexdigest()


def release_roots(skip_usb: bool) -> list[str]:
    roots = list(ALWAYS_ROOTS)
    if not skip_usb:
        roots.extend(USB_ROOTS)
    return roots


def _root_paths(out_dir: Path, root: str) -> list[Path]:
    """Every regular file under a shipped root, sorted."""
    path = out_dir / root
    if path.is_symlink():
        raise SystemExit(
            f"build_release_inventory: shipped root is a symlink: {path}")
    if path.is_dir():
        return sorted(p for p in path.rglob("*") if not p.is_dir())
    return [path]


def build_inventory(out_dir: Path, skip_usb: bool, release: str) -> dict[str, Any]:
    artifacts: list[dict[str, Any]] = []
    missing: list[str] = []
    for root in release_roots(skip_usb):
        path = out_dir / root
        if not path.exists():
            missing.append(str(path))
            continue
        for file_path in _root_paths(out_dir, root):
            if file_path.is_symlink():
                raise SystemExit(
                    "build_release_inventory: refusing to record a symlink: "
                    f"{file_path}")
            artifacts.append({
                "path": file_path.relative_to(out_dir).as_posix(),
                "sha256": sha256_file(file_path),
                "size": file_path.stat().st_size,
            })
    if missing:
        raise SystemExit(
            "build_release_inventory: incomplete release, missing:\n  "
            + "\n  ".join(missing)
            + "\n  build the artifact before recording the inventory")
    artifacts.sort(key=lambda item: item["path"])
    return {
        "schema": SCHEMA_VERSION,
        "release": release,
        "firmware": firmware_id(),
        "roots": release_roots(skip_usb),
        "artifacts": artifacts,
    }


def load_inventory(path: Path) -> dict[str, Any]:
    try:
        data = json.loads(path.read_text())
    except OSError as exc:
        raise SystemExit(f"build_release_inventory: cannot read {path}: {exc}")
    except json.JSONDecodeError as exc:
        raise SystemExit(f"build_release_inventory: {path} is not JSON: {exc}")
    if not isinstance(data, dict):
        raise SystemExit(f"build_release_inventory: {path} is not an object")
    return data


def _inside_roots(path: str, roots: list[str]) -> bool:
    return any(path == root or path.startswith(root + "/") for root in roots)


def verify_inventory(out_dir: Path, inventory: dict[str, Any],
                     skip_usb: bool) -> list[str]:
    findings: list[str] = []
    if inventory.get("schema") != SCHEMA_VERSION:
        findings.append(
            f"inventory schema {inventory.get('schema')!r} != {SCHEMA_VERSION}")

    roots = inventory.get("roots")
    if not isinstance(roots, list) or not all(isinstance(r, str) for r in roots):
        return findings + ["inventory 'roots' is not a list of paths"]
    expected_roots = release_roots(skip_usb)
    if sorted(roots) != sorted(expected_roots):
        findings.append(
            "inventory roots {} do not match this build's shipped roots {} "
            "(rebuild the inventory)".format(sorted(roots), sorted(expected_roots)))

    artifacts = inventory.get("artifacts")
    if not isinstance(artifacts, list):
        return findings + ["inventory 'artifacts' is not a list"]
    listed: dict[str, dict[str, Any]] = {}
    for item in artifacts:
        if (not isinstance(item, dict)
                or not isinstance(item.get("path"), str)
                or not isinstance(item.get("sha256"), str)
                or not isinstance(item.get("size"), int)):
            findings.append(f"malformed inventory entry: {item!r}")
            continue
        path = item["path"]
        if path in listed:
            findings.append(f"{path} — listed twice in the inventory")
            continue
        if path.startswith("/") or ".." in Path(path).parts:
            findings.append(f"{path} — inventory path escapes the release")
            continue
        if not _inside_roots(path, roots):
            findings.append(f"{path} — not under a shipped root")
            continue
        listed[path] = item

    actual: set[str] = set()
    for root in roots:
        root_path = out_dir / root
        if not root_path.exists():
            findings.append(f"missing shipped root: {root_path}")
            continue
        for file_path in _root_paths(out_dir, root):
            actual.add(file_path.relative_to(out_dir).as_posix())

    for path in sorted(actual - listed.keys()):
        findings.append(
            f"extra file not in the inventory: {out_dir / path} "
            "(rebuild the inventory)")

    for path, item in sorted(listed.items()):
        file_path = out_dir / path
        if path not in actual:
            findings.append(f"missing artifact: {file_path}")
            continue
        if file_path.is_symlink():
            findings.append(f"{file_path} — symlink, not a shipped file")
            continue
        size = file_path.stat().st_size
        if size != item["size"]:
            findings.append(
                f"{file_path} — size {size} != inventory {item['size']}")
            continue
        digest = sha256_file(file_path)
        if digest != item["sha256"]:
            findings.append(
                f"{file_path} — sha256 {digest} != inventory {item['sha256']}")
    return findings


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    action = parser.add_mutually_exclusive_group(required=True)
    action.add_argument("--write", action="store_true",
                        help="write the inventory (build step)")
    action.add_argument("--verify", action="store_true",
                        help="verify a build against its inventory (preflight)")
    parser.add_argument("--out-dir", type=Path, required=True,
                        help="release output directory (OUT_DIR)")
    parser.add_argument("--out", type=Path, default=None,
                        help="inventory path (default: OUT_DIR/clean.json)")
    parser.add_argument("--skip-usb", action="store_true",
                        help="the build produced no usb.img/regions.json")
    parser.add_argument("--release",
                        default=os.environ.get("SCOURGE_RELEASE", "clean"),
                        help="release label recorded in the inventory")
    args = parser.parse_args(argv)

    out_dir = args.out_dir
    out = args.out or (out_dir / "clean.json")
    if not out_dir.is_dir():
        print(f"build_release_inventory: no such output dir: {out_dir}",
              file=sys.stderr)
        return 2

    if args.write:
        inventory = build_inventory(out_dir, args.skip_usb, args.release)
        out.write_text(json.dumps(inventory, indent=2, sort_keys=True) + "\n")
        print(f"INVENTORY: wrote {out} ({len(inventory['artifacts'])} artifacts)")
        return 0

    if not out.is_file():
        print(f"build_release_inventory: no inventory at {out}; "
              "the build writes it before preflight", file=sys.stderr)
        return 2
    inventory = load_inventory(out)
    findings = verify_inventory(out_dir, inventory, args.skip_usb)
    if findings:
        for line in findings:
            print(f"INVENTORY: {line}", file=sys.stderr)
        print(f"INVENTORY: FAIL ({len(findings)} finding(s))", file=sys.stderr)
        return 1
    print(f"INVENTORY: OK ({len(inventory['artifacts'])} artifacts)")
    return 0


if __name__ == "__main__":
    sys.exit(main())
