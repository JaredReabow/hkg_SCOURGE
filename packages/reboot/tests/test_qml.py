#!/usr/bin/env python3
# SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
# SPDX-License-Identifier: AGPL-3.0-only
"""Offline checks for the independent Reboot QML.

There is no Qt runtime in the build environment, so this validates the
source-level adapter contract and relative imports instead.
"""
from __future__ import annotations

import re
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
QML = ROOT / "artifacts" / "qml" / "AppHomeScreen" / "qml_eco3.0"
PAGE = QML / "HomeScreen" / "scourge-packages" / "reboot" / "Page.qml"
TILE = QML / "component" / "scourge-packages" / "reboot" / "Tile.qml"

errors: list[str] = []


def read(path: Path) -> str:
    return path.read_text(encoding="utf-8")


def need(path: Path, needle: str) -> None:
    if needle not in read(path):
        errors.append(f"{path.relative_to(ROOT)}: missing {needle!r}")


def forbid(path: Path, needle: str) -> None:
    if needle in read(path):
        errors.append(f"{path.relative_to(ROOT)}: must not contain {needle!r}")


def check_imports(path: Path) -> None:
    text = read(path)
    shared = {(QML / "component").resolve(), (QML / "component" / "common").resolve()}
    for match in re.finditer(r'^import "([^"]+)"', text, re.M):
        target = (path.parent / match.group(1)).resolve()
        # Shared component dirs are runtime-provided and not part of the
        # package delta; the depth must still land exactly on them.
        if target not in shared and not target.is_dir():
            errors.append(
                f"{path.relative_to(ROOT)}: import {match.group(1)!r} "
                f"resolves to {target}, not a shared component dir"
            )


for path in (PAGE, TILE):
    check_imports(path)

# Adapter contract: generation handshake and close hook.
need(PAGE, "property int qmlGeneration")
need(PAGE, "property var entry")
need(PAGE, "property var pageHost")
need(PAGE, "signal closeRequested()")
need(TILE, "property int qmlGeneration")
need(TILE, "signal activated()")

# Passive content: the adapter owns geometry, focus, visibility and the shield.
for needle in ("property bool requested", "property bool atOtherApp",
               "focus:", "goHome", "property bool visible"):
    forbid(PAGE, needle)
need(PAGE, "pageHost.requested")
need(PAGE, "startOpenAnimation")
for needle in ("width: 306", "height: 249", "signal clicked()"):
    forbid(TILE, needle)
if "MouseArea" in read(PAGE):
    errors.append("Page.qml: must not own an input shield (adapter owns it)")

# Independence: no other app's state, port, wording or asset path.
LEGACY = "twe" + "aks"
for needle in ("8091", "/rw_data/" + LEGACY, "status.json",
               "Reinstall " + LEGACY.title(), "AppHomeModel",
               LEGACY.upper() + "_PAYLOAD"):
    forbid(PAGE, needle)
for needle in (LEGACY + "_icon", LEGACY.upper() + "_PAYLOAD"):
    forbid(TILE, needle)

# Whole-package regression: no text file may name the retired app, its port,
# its state or its payload marker.
for path in ROOT.rglob("*"):
    if "out" in path.parts or path.name == "reboot_daemon" or not path.is_file():
        continue
    if path.resolve() == Path(__file__).resolve():
        continue
    try:
        text = path.read_text(encoding="utf-8")
    except (OSError, UnicodeDecodeError):
        continue
    lowered = text.lower()
    for needle in (LEGACY, "8091", "/rw_data/" + LEGACY, "status.json"):
        if needle in lowered:
            errors.append(f"{path.relative_to(ROOT)}: contains legacy reference {needle!r}")
need(PAGE, "8092")
need(TILE, "/app/share/AppHomeScreen/reboot/reboot_icon_n.png")

# The new daemon status fields, not the retired app schema.
for needle in ("reboot_state", "reboot_error", "home_seq", "smack_ok"):
    forbid(PAGE, needle)
need(PAGE, "serviceState")

if errors:
    print("\n".join(errors), file=sys.stderr)
    raise SystemExit(1)
print("PASS: reboot QML adapter contract and independence checks")
