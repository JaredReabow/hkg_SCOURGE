#!/usr/bin/env python3
# SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
# SPDX-License-Identifier: AGPL-3.0-only
"""Stage the shipped Tweaks QML into an offline Qt 6 test tree.

The product page runs inside AppHomeScreen, where `defineModel`,
`ConstantModel` and `HMIEVENTS` are C++ context properties. A QML test cannot
inject context properties, and a QML singleton cannot declare the stock
upper-case names (`ConstantModel.FONT_SIZE_39`) or be named with a lower-case
type name (`defineModel`). This helper therefore maps only those identifiers:
`ConstantModel.<TOKEN>` becomes the documented value from docs/ui/tokens.md,
`defineModel.<key>` becomes the `ThemeAssets` stub, and the HMIEVENTS beep
constant becomes its numeric event id. Everything else keeps running against
the shipped file with first-party stubs, and any un-mapped token stops the
test instead of silently compiling an undefined identifier.
"""
from __future__ import annotations

import argparse
import re
import shutil
from pathlib import Path

PRODUCT_FILES = [
    "HomeScreen/scourge-packages/tweaks/Page.qml",
    "component/scourge-packages/tweaks/ControlRow.qml",
    "component/scourge-packages/tweaks/Tile.qml",
    "component/scourge-packages/tweaks/TweaksText.qml",
    "component/scourge-packages/tweaks/QVerticalButton.qml",
    "component/scourge-packages/tweaks/Q_StraightScrollBar_Opt.qml",
    "component/scourge-packages/tweaks/qmldir",
    "component/scourge-packages/tweaks/controls/Toggle.qml",
    "component/scourge-packages/tweaks/controls/Slider.qml",
    "component/scourge-packages/tweaks/controls/Select.qml",
    "component/scourge-packages/tweaks/controls/Timezone.qml",
    "component/scourge-packages/tweaks/controls/Action.qml",
]

# Values from docs/ui/tokens.md §2/§3/§6.
TOKENS = {
    "FONT_SIZE_24": "24",
    "FONT_SIZE_27": "27",
    "FONT_SIZE_33": "33",
    "FONT_SIZE_39": "39",
    "FONT_SIZE_42": "42",
    "FONT_SIZE_48": "48",
    "MENU_LIST_HEIGHT": "108",
    "APP_HOME_POPUP_BUTTON_HEIGHT": "78",
    "APP_HOME_POPUP_1LINE_HEIGHT": "297",
    "APP_HOME_POPUP_TEXT_LINE_SPACING": "45",
    "CONTENT_WITH_MENUBAR_AREA_HEIGHT": "630",
    "SCREEN_WIDTH": "1280",
    "STRAIGHT_SCROLL_WIDTH": "15",
    "NMODE_COLOR_SPORT": '"#f94c3b"',
    "GENERAL_COLOR_BLACK": '"#000000"',
    "GENERAL_COLOR_BRIGHT_GREY": '"#FAFAFA"',
    "GENERAL_COLOR_BLACK_HMC": '"#060a10"',
    "GENERAL_COLOR_WHITE": '"#ffffff"',
    "GENERAL_OPACITY_PERCENT_70": "0.7",
}

CONSTANT_RE = re.compile(r"ConstantModel\.([A-Z0-9_]+)")
HMIEVENTS_IMPORT_RE = re.compile(r"^import HMIEVENTS 1\.0\s*$", re.MULTILINE)


def rewrite(text: str, name: str) -> str:
    def token(match: re.Match[str]) -> str:
        key = match.group(1)
        if key not in TOKENS:
            raise SystemExit(
                f"{name}: ConstantModel.{key} has no offline token value; "
                "add it to prepare_qml.py from docs/ui/tokens.md")
        return TOKENS[key]

    text = HMIEVENTS_IMPORT_RE.sub("", text)
    text = CONSTANT_RE.sub(token, text)
    text = text.replace("defineModel.", "ThemeAssets.")
    text = text.replace("HMIEVENTS.EVT_HOME_SOUND_BEEP_PLAY", "0")
    lines = text.splitlines()
    last_import = max(i for i, line in enumerate(lines)
                      if line.startswith("import "))
    lines.insert(last_import + 1, "import ScourgeStubs 1.0")
    text = "\n".join(lines) + "\n"
    code = "\n".join(line for line in lines
                     if not line.lstrip().startswith("//"))
    for marker in ("ConstantModel.", "defineModel.", "HMIEVENTS"):
        if marker in code:
            raise SystemExit(f"{name}: unmapped {marker} survived rewriting")
    return text


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--source", required=True, help="qml_eco3.0 artifact root")
    parser.add_argument("--work", required=True, help="test QML tree")
    parser.add_argument("--support", required=True, help="tests/qt/support")
    parser.add_argument("--assets", required=True, help="first-party tile icons")
    args = parser.parse_args()
    source = Path(args.source)
    work = Path(args.work)
    support = Path(args.support)

    for relative in PRODUCT_FILES:
        src = source / relative
        if not src.is_file():
            raise SystemExit(f"missing product QML: {src}")
        dest = work / relative
        dest.parent.mkdir(parents=True, exist_ok=True)
        if src.suffix == ".qml":
            dest.write_text(rewrite(src.read_text(encoding="utf-8"), relative),
                            encoding="utf-8")
        else:
            shutil.copyfile(src, dest)

    common = work / "component/common"
    common.mkdir(parents=True, exist_ok=True)
    for stub in sorted((support / "common").glob("*.qml")):
        shutil.copyfile(stub, common / stub.name)
    shutil.copyfile(support / "component/QHMI_ToggleButton.qml",
                    work / "component/QHMI_ToggleButton.qml")

    assets = work / "component/scourge-packages/tweaks/assets"
    assets.mkdir(parents=True, exist_ok=True)
    for icon in sorted(Path(args.assets).glob("*.png")):
        shutil.copyfile(icon, assets / icon.name)

    imports = work / "imports/ScourgeStubs"
    imports.mkdir(parents=True, exist_ok=True)
    for stub in sorted((support / "stubs").iterdir()):
        shutil.copyfile(stub, imports / stub.name)
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
