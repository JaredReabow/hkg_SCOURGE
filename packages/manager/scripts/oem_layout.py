#!/usr/bin/env python3
# SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
# SPDX-License-Identifier: AGPL-3.0-only
"""Validate or write the manager's OEM Home layout capture.

``/rw_data/scourge/ui/oem_layout.json`` is the occupied-cell map the manager
reads before it places a custom tile
(``crates/scourge-core/src/layout.rs``). The map is owner-supplied: this tool
validates an existing capture, or writes one from cells the operator passes
explicitly. It never invents occupied cells.

There is deliberately no ``--from-qml`` mode. The stock
``QHMI_HomeScreenMain_Advanced.qml`` builds its grid at runtime from
``AppHomeModel.prepareAdvancedDisplayList(...)``; the file has no occupied-cell
list to parse. The only valid observation sources are the owner's own unit and
the external stock-init reference VM (``docs/24-reference-vm.md``). The
SCOURGE ``tools/vm`` lab is not a source: its Home is synthetic and its harness
fabricates the capture. ``packages/battery/backup/AppHomeScreen/`` is a stock
restoration backup kept for hash reference, not an occupancy source, and
``packages/battery/backup/hello/`` is already hello-patched.

Both modes fail closed on an empty ``occupied`` list unless ``--synthetic`` is
passed: the manager reads an empty list as "every OEM cell is free" and would
place custom tiles over the OEM grid. The document schema has no field for that
assertion, so ``--synthetic`` is never persisted and must be repeated on every
read of a synthetic capture; it is a CLI warning, not a property of the file.
"""
from __future__ import annotations

import argparse
import json
import os
import re
import sys
import tempfile
from pathlib import Path
from typing import Any, Iterable, Sequence

UINT32_MAX = 0xFFFFFFFF
TOP_LEVEL_KEYS = ("pages", "cells_per_page", "occupied", "all_apps")
CELL_KEYS = ("page", "cell")
TOKEN_RE = re.compile(r"([1-9][0-9]*):(0|[1-9][0-9]*)\Z")


class LayoutError(ValueError):
    """A capture that the manager must not read."""


def _reject_constant(name: str) -> None:
    raise LayoutError(f"non-finite number {name} is not allowed in a layout capture")


def _no_duplicate_keys(pairs: list[tuple[str, Any]]) -> dict[str, Any]:
    seen: set[str] = set()
    for key, _ in pairs:
        if key in seen:
            raise LayoutError(f"duplicate JSON object key {key!r}")
        seen.add(key)
    return dict(pairs)


def _uint32(value: Any, label: str, minimum: int) -> int:
    if type(value) is bool:
        raise LayoutError(f"{label} must be an integer, not a boolean")
    if type(value) is not int:
        raise LayoutError(
            f"{label} must be an integer, got {type(value).__name__}")
    if value < minimum:
        raise LayoutError(f"{label} must be >= {minimum}, got {value}")
    if value > UINT32_MAX:
        raise LayoutError(
            f"{label} must fit an unsigned 32-bit integer (<= {UINT32_MAX}), "
            f"got {value}")
    return value


def _require_keys(value: dict[str, Any], required: Sequence[str], label: str) -> None:
    missing = [key for key in required if key not in value]
    unknown = sorted(key for key in value if key not in required)
    if not missing and not unknown:
        return
    details = []
    if missing:
        details.append("missing " + ", ".join(missing))
    if unknown:
        details.append("unknown " + ", ".join(unknown))
    raise LayoutError(
        f"{label} keys must be exactly {', '.join(required)} "
        f"({'; '.join(details)})")


def validate_document(document: Any) -> dict[str, Any]:
    """Validate the exact schema ``layout.rs`` expects and return it unchanged.

    Stricter than the manager's serde struct on purpose: unknown keys, duplicate
    cells and booleans masquerading as integers are capture mistakes, not a
    layout. The four accepted keys are the four the manager reads.
    """
    if type(document) is not dict:
        raise LayoutError(
            f"layout capture must be a JSON object, got {type(document).__name__}")
    _require_keys(document, TOP_LEVEL_KEYS, "top-level")

    pages = _uint32(document["pages"], "pages", 1)
    cells_per_page = _uint32(document["cells_per_page"], "cells_per_page", 1)

    all_apps = document["all_apps"]
    if type(all_apps) is not bool:
        raise LayoutError("all_apps must be true or false")

    occupied = document["occupied"]
    if type(occupied) is not list:
        raise LayoutError(
            f"occupied must be a JSON array, got {type(occupied).__name__}")

    seen: dict[tuple[int, int], int] = {}
    for index, cell in enumerate(occupied):
        label = f"occupied[{index}]"
        if type(cell) is not dict:
            raise LayoutError(
                f"{label} must be a JSON object, got {type(cell).__name__}")
        _require_keys(cell, CELL_KEYS, label)
        page = _uint32(cell["page"], f"{label}.page", 1)
        cell_index = _uint32(cell["cell"], f"{label}.cell", 0)
        if page > pages:
            raise LayoutError(
                f"{label}.page {page} is outside 1..{pages}")
        if cell_index >= cells_per_page:
            raise LayoutError(
                f"{label}.cell {cell_index} is outside 0..{cells_per_page - 1}")
        key = (page, cell_index)
        if key in seen:
            raise LayoutError(
                f"duplicate occupied cell page={page} cell={cell_index} "
                f"(occupied[{seen[key]}] and occupied[{index}])")
        seen[key] = index
    return document


def load_document(path: Path) -> dict[str, Any]:
    """Read and validate a capture, with file and JSON errors made explicit."""
    try:
        raw = path.read_bytes()
    except OSError as error:
        raise LayoutError(f"cannot read {path}: {error.strerror or error}") from error
    try:
        text = raw.decode("utf-8")
    except UnicodeDecodeError as error:
        raise LayoutError(f"{path} is not UTF-8 text: {error}") from error
    try:
        value = json.loads(
            text,
            parse_constant=_reject_constant,
            object_pairs_hook=_no_duplicate_keys,
        )
    except json.JSONDecodeError as error:
        raise LayoutError(f"{path} is not valid JSON: {error}") from error
    return validate_document(value)


def parse_occupied(values: Iterable[str]) -> list[dict[str, int]]:
    """Parse ``PAGE:CELL`` tokens (space and/or comma separated)."""
    cells: list[dict[str, int]] = []
    for value in values:
        for token in re.split(r"[\s,]+", value.strip()):
            if not token:
                continue
            match = TOKEN_RE.fullmatch(token)
            if not match:
                raise LayoutError(
                    f"invalid PAGE:CELL token {token!r}; expected e.g. 1:0")
            cells.append({
                "page": _uint32(int(match.group(1)), f"token {token!r} page", 1),
                "cell": _uint32(int(match.group(2)), f"token {token!r} cell", 0),
            })
    return cells


def _fsync_directory(path: Path) -> None:
    """Best-effort durability polish; the rename already made the write atomic."""
    flags = os.O_RDONLY | getattr(os, "O_DIRECTORY", 0)
    try:
        descriptor = os.open(path, flags)
    except OSError:
        return
    try:
        os.fsync(descriptor)
    except OSError:
        pass
    finally:
        os.close(descriptor)


def write_document(path: Path, document: dict[str, Any]) -> None:
    """Write a validated capture atomically with mode 0644."""
    validate_document(document)
    payload = (json.dumps(document, indent=2, allow_nan=False) + "\n").encode("utf-8")

    path = Path(path)
    parent = path.parent if path.parent != Path("") else Path(".")
    if not parent.is_dir():
        raise LayoutError(f"parent directory does not exist: {parent}")
    if path.exists() and path.is_dir():
        raise LayoutError(f"destination is a directory: {path}")

    descriptor, temporary_name = tempfile.mkstemp(
        prefix=f".{path.name}.", suffix=".tmp", dir=str(parent))
    temporary = Path(temporary_name)
    try:
        os.fchmod(descriptor, 0o644)
        try:
            handle = os.fdopen(descriptor, "wb")
        except Exception:
            os.close(descriptor)
            descriptor = -1
            raise
        descriptor = -1
        with handle:
            handle.write(payload)
            handle.flush()
            os.fsync(handle.fileno())
        os.replace(temporary, path)
        temporary = None
        _fsync_directory(parent)
    finally:
        if descriptor >= 0:
            os.close(descriptor)
        if temporary is not None:
            try:
                temporary.unlink()
            except FileNotFoundError:
                pass


def _uint32_argument(text: str) -> int:
    try:
        value = int(text, 10)
    except ValueError as error:
        raise argparse.ArgumentTypeError(
            f"expected an unsigned integer, got {text!r}") from error
    if value < 0 or value > UINT32_MAX:
        raise argparse.ArgumentTypeError(
            f"expected an unsigned 32-bit integer, got {text!r}")
    return value


def build_parser() -> argparse.ArgumentParser:
    parser = argparse.ArgumentParser(
        description=(
            "Validate or write /rw_data/scourge/ui/oem_layout.json, the "
            "owner-supplied occupied-cell map the manager reads before it "
            "places Home tiles. This tool never invents occupied cells."
        ),
        epilog=(
            "Capture source: the stock QHMI_HomeScreenMain_Advanced.qml creates "
            "its grid at runtime from AppHomeModel.prepareAdvancedDisplayList(); "
            "the file has no occupied-cell list, so there is no --from-qml mode. "
            "Read the real map from the owner's unit or the external stock-init "
            "reference VM (docs/24); the tools/vm lab Home is synthetic. An "
            "empty occupied list makes the manager treat every OEM cell as free, "
            "so both --write and --validate refuse it unless --synthetic is "
            "given. --synthetic is not stored in the document: repeat it on "
            "every validation of a synthetic capture."
        ),
        formatter_class=argparse.RawDescriptionHelpFormatter,
    )
    mode = parser.add_mutually_exclusive_group(required=True)
    mode.add_argument("--validate", metavar="PATH",
                      help="validate an existing capture and exit")
    mode.add_argument("--write", metavar="PATH",
                      help="atomically write a capture from the explicit cells")
    parser.add_argument("--pages", type=_uint32_argument, metavar="N",
                        help="OEM page count (write only)")
    parser.add_argument("--cells-per-page", type=_uint32_argument, metavar="N",
                        help="OEM cells per page (write only)")
    parser.add_argument("--occupied", nargs="*", metavar="PAGE:CELL",
                        help="occupied OEM cell(s), e.g. 1:0 or 1:0,1:1 "
                             "(write only; pass empty only with --synthetic)")
    apps = parser.add_mutually_exclusive_group()
    apps.add_argument("--all-apps", dest="all_apps", action="store_true",
                      default=None,
                      help="the OEM All Apps host is available (write only)")
    apps.add_argument("--no-all-apps", dest="all_apps", action="store_false",
                      default=None,
                      help="the OEM All Apps host is unavailable (write only)")
    parser.set_defaults(all_apps=None)
    parser.add_argument("--synthetic", action="store_true",
                        help="assert this is a synthetic/test image with an "
                             "empty occupied list (accepted by --write and "
                             "--validate; not persisted in the document)")
    return parser


def _summarise(path: Path, document: dict[str, Any]) -> str:
    return (
        f"{path}: pages={document['pages']} "
        f"cells_per_page={document['cells_per_page']} "
        f"occupied={len(document['occupied'])} "
        f"all_apps={str(document['all_apps']).lower()}"
    )


def main(argv: Sequence[str] | None = None) -> int:
    parser = build_parser()
    args = parser.parse_args(argv)

    write_options = (
        args.pages is not None
        or args.cells_per_page is not None
        or args.occupied is not None
        or args.all_apps is not None
    )
    if args.validate is not None:
        if write_options:
            parser.error("--pages, --cells-per-page, --occupied, --all-apps "
                         "and --no-all-apps require --write")
        path = Path(args.validate)
        try:
            document = load_document(path)
        except LayoutError as error:
            print(f"error: {error}", file=sys.stderr)
            return 1
        if document["occupied"] and args.synthetic:
            print("error: --synthetic applies only to an empty capture; "
                  f"this one lists {len(document['occupied'])} occupied cell(s)",
                  file=sys.stderr)
            return 1
        if not document["occupied"]:
            if not args.synthetic:
                print(f"error: {_summarise(path, document)}: occupied is empty, "
                      "which the manager reads as every OEM cell being free and "
                      "would place custom tiles over the OEM grid. Refusing to "
                      "validate it; pass --synthetic only for a synthetic/test "
                      "image, or supply the owner's capture.",
                      file=sys.stderr)
                return 1
            print("WARNING: empty occupied list accepted as synthetic/test "
                  "data; --synthetic is not stored in the document, so a "
                  "synthetic capture cannot be told apart from a real one",
                  file=sys.stderr)
        print(f"OK: {_summarise(path, document)}")
        return 0

    if args.pages is None:
        parser.error("--pages is required with --write")
    if args.cells_per_page is None:
        parser.error("--cells-per-page is required with --write")
    if args.occupied is None:
        parser.error("--occupied is required with --write; pass it empty only "
                     "with --synthetic for a test image")
    if args.all_apps is None:
        parser.error("--all-apps or --no-all-apps is required with --write")

    try:
        occupied = parse_occupied(args.occupied)
        if not occupied and not args.synthetic:
            parser.error("refusing an empty OEM capture; pass --synthetic only "
                         "for a synthetic/test image, or supply the real cells")
        if occupied and args.synthetic:
            parser.error("--synthetic applies only to an empty capture")
        document = validate_document({
            "pages": args.pages,
            "cells_per_page": args.cells_per_page,
            "occupied": occupied,
            "all_apps": args.all_apps,
        })
        path = Path(args.write)
        write_document(path, document)
    except (LayoutError, OSError) as error:
        print(f"error: {error}", file=sys.stderr)
        return 1

    if not document["occupied"]:
        print("WARNING: empty occupied list written for a synthetic/test image; "
              "a real fresh-root install must use the owner's capture",
              file=sys.stderr)
    print(f"wrote {_summarise(path, document)}")
    return 0


if __name__ == "__main__":
    sys.exit(main())
