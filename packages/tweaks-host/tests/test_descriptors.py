#!/usr/bin/env python3
# SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
# SPDX-License-Identifier: AGPL-3.0-only
"""Static checks for the Tweaks control descriptors.

The page renders `group` headers, one-line `description`s and an action's
`danger` flag, so the descriptors must carry them and the embedded manifest
copy must stay byte-identical to `ui/contributions.json`.
"""
from __future__ import annotations

import json
from pathlib import Path

MODULES = [
    "tweaks-night-mode",
    "tweaks-deep-red",
    "tweaks-disclaimer",
    "tweaks-auto-dst",
    "tweaks-ota-block",
    "tweaks-dlt",
    "tweaks-debloat-preload",
    "tweaks-debloat-dlt-throttle",
    "tweaks-debloat-home-qml",
    "tweaks-debloat-plugin-trim",
    "tweaks-debloat-smack-cache",
    "tweaks-debloat-ui-gate",
    "tweaks-debloat-systemd-tune",
]
EXPECTED_GROUPS = {
    "night-mode.cluster": "Night mode",
    "night-mode.projection": "Night mode",
    "night-mode.identify-front": "Diagnostics",
    "night-mode.release": "Diagnostics",
    "deep-red.enabled": "Display",
    "disclaimer.enabled": "Safety",
    "disclaimer.timeout": "Safety",
    "auto-dst.enabled": "Clock",
    "auto-dst.zone": "Clock",
    "ota-block.enabled": "Updates",
    "dlt.context": "Diagnostics",
    "dlt.level": "Diagnostics",
    "debloat.preload.enabled": "Debloat",
    "debloat.dlt-throttle.enabled": "Debloat",
    "debloat.home-qml.enabled": "Debloat",
    "debloat.plugin-trim.enabled": "Debloat",
    "debloat.smack-cache.enabled": "Debloat",
    "debloat.ui-gate.enabled": "Debloat",
    "debloat.systemd-tune.enabled": "Debloat",
}
PACKAGES = Path(__file__).resolve().parents[2]
seen: dict[str, dict] = {}

for module in MODULES:
    source = PACKAGES / module / "ui" / "contributions.json"
    manifest_path = PACKAGES / module / "manifest.json"
    document = json.loads(source.read_text(encoding="utf-8"))
    manifest = json.loads(manifest_path.read_text(encoding="utf-8"))
    embedded = manifest["ui"]["contributions"]
    assert embedded == [document], (
        f"{module}: embedded manifest descriptor differs from {source}")
    canonical = json.dumps(document, indent=2) + "\n"
    assert source.read_text(encoding="utf-8") == canonical, (
        f"{module}: {source} is not canonical indent=2 JSON")
    assert json.dumps(embedded[0], indent=2) + "\n" == canonical, (
        f"{module}: embedded descriptor is not byte-equal to {source}")
    for control in document["controls"]:
        control_id = control["id"]
        assert control_id not in seen, f"duplicate control {control_id}"
        seen[control_id] = control
        assert control["allow_driving"] is True, (
            f"{control_id}: Tweaks controls stay usable while driving")
        group = control.get("group")
        assert isinstance(group, str) and group, f"{control_id}: missing group"
        assert group == EXPECTED_GROUPS[control_id], (
            f"{control_id}: group {group!r} != {EXPECTED_GROUPS[control_id]!r}")
        description = control.get("description")
        assert isinstance(description, str) and description, (
            f"{control_id}: missing description")
        assert "\n" not in description, f"{control_id}: description is not one line"
        assert len(description) <= 60, f"{control_id}: description is too long"
        if control["kind"] == "action":
            assert isinstance(control.get("confirm"), str)
        else:
            assert "danger" not in control, (
                f"{control_id}: danger is only valid on actions")

assert set(seen) == set(EXPECTED_GROUPS), (sorted(seen), sorted(EXPECTED_GROUPS))
assert seen["night-mode.release"].get("danger") is True, (
    "night-mode.release must keep danger: true")
assert seen["night-mode.identify-front"].get("danger") is None
print("PASS: Tweaks descriptors carry group/description and the danger split")
