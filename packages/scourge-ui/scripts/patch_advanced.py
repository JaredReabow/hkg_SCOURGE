#!/usr/bin/env python3
# SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
# SPDX-License-Identifier: AGPL-3.0-only
"""Add the SCOURGE tile + overlay to QHMI_HomeScreenMain_Advanced.qml.

Usage: patch_advanced.py <stock-advanced.qml> <output.qml>

The tile joins the first-party pool used by qml_layout.py. The page is a
full-screen overlay at z: 2000 following docs/ui/APP_OVERLAY_CHECKLIST.md.
The final placement is normalized by packages/common/qml_layout.py so this
patcher does not hard-code page coordinates.
"""
import re
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parents[3]
sys.path.insert(0, str(ROOT / "packages" / "common"))
import qml_layout  # noqa: E402

MARKER = "// SCOURGE_UI_PAYLOAD_V1"


def block_end(text: str, start: int) -> int:
    return qml_layout.block_end(text, start)


def find_page_anchor(text: str, page: int) -> int:
    menu = "menuPage" if page == 1 else f"menuPage{page}"
    page_marker = f"                QMenuPageNoDrag{{\n                    id: {menu}"
    hello_marker = f"                HelloTile {{\n                    id: helloTile{page}"
    for marker in (hello_marker, page_marker):
        pos = text.find(marker)
        if pos >= 0:
            return pos
    return -1


def tile_block(page: int, menu: str) -> str:
    cond = f"slot !== null && slot.page === {page - 1}"
    return f"""                ScourgeTile {{
                    id: scourgeTile{page}
                    property var slot: firstEmptySlot(0)
                    visible: {cond}
                    x: {menu}.x + ({cond} ? (slot.index % k_nbrOfColumns) * k_itemWidth : 0)
                    y: {menu}.y + ({cond} ? Math.floor(slot.index / k_nbrOfColumns) * k_itemHeight : 0)
                    width: k_itemWidth
                    height: k_itemHeight
                    z: 5
                    onClicked: scourgePage.open()
                }}
"""


def insert_tiles(text: str) -> str:
    for page, menu in ((1, "menuPage"), (2, "menuPage2"), (3, "menuPage3")):
        if f"id: scourgeTile{page}" in text:
            continue
        pos = find_page_anchor(text, page)
        if pos < 0:
            raise SystemExit(f"cannot find app page {page} in the stock QML")
        # Insert before the existing first tile/menu block so the new tile is
        # a sibling; qml_layout.normalize then assigns its ordinal.
        text = text[:pos] + tile_block(page, menu) + "\n" + text[pos:]
    return text


def insert_overlay(text: str) -> str:
    if "id: scourgePage" in text:
        return text
    overlay = """    ScourgePage {
        id: scourgePage
        x: 0
        y: ConstantModel.MENU_BAR_Y
        width: AppHomeModel.isWideScr ? DEVICE_WIDTH : ConstantModel.SCREEN_WIDTH
        height: DEVICE_HEIGHT - ConstantModel.MENU_BAR_Y
        z: 2000
        onGoHome: close()
        onTerminalOskActiveChanged: root.scourgeTerminalOsk = terminalOskActive
    }

"""
    # Insert before the final root closing brace, after existing overlays.
    pos = text.rfind("\n}")
    if pos < 0:
        raise SystemExit("cannot find the root closing brace")
    return text[:pos] + "\n" + overlay + text[pos:]


OSK_PROPERTY = "property bool scourgeTerminalOsk: false"
TOKEN = re.compile(
    r'//[^\n]*|/\*.*?\*/|"(?:\\.|[^"\\])*"|\'(?:\\.|[^\'\\])*\'|[{}]', re.S)


def line_depths(region: str):
    """Yield (offset, depth, comment_line, code_line) for QML code lines.

    Comments and strings are masked before depth is counted, so a property
    inside a comment or a nested object is never treated as a root property.
    """
    comment = list(region)
    code = list(region)
    for token in TOKEN.finditer(region):
        text = token.group(0)
        if text in ("{", "}"):
            continue
        is_comment = text.startswith("//") or text.startswith("/*")
        for index in range(token.start(), token.end()):
            if code[index] not in "\r\n":
                code[index] = " "
                if is_comment:
                    comment[index] = " "
    comment_masked = "".join(comment)
    code_masked = "".join(code)
    depth = 0
    pos = 0
    for code_line in code_masked.splitlines(keepends=True):
        comment_line = comment_masked[pos:pos + len(code_line)]
        yield pos, depth, comment_line, code_line
        depth += code_line.count("{") - code_line.count("}")
        pos += len(code_line)


def add_osk_exemption(text: str) -> str:
    """Keep the QRootScreen enabled while the root shell owns the stock OSK.

    The stock root binds isEnable to !sysPopupShowing, which disables every
    descendant and clears the command field's focus when the keyboard popup
    shows. `scourgeTerminalOsk` is false for every other popup, so those still
    close the shell through ScourgePage. Only the root's own isEnable property
    (brace depth 1 inside the single root QRootScreen) is accepted.
    """
    roots = list(re.finditer(r"(?m)^[ \t]*QRootScreen[ \t]*\{", text))
    if len(roots) != 1:
        raise SystemExit(
            "the stock QML must have exactly one root QRootScreen block")
    root = roots[0]
    try:
        block_end(text, root.start())
    except ValueError as exc:
        raise SystemExit(f"malformed QRootScreen block: {exc}")
    newline_at = text.find("\n", root.end())
    if newline_at < 0:
        raise SystemExit("malformed QRootScreen opening line")
    insert_at = newline_at + 1
    newline = "\r\n" if text[insert_at - 2:insert_at] == "\r\n" else "\n"
    text = (text[:insert_at] + "    " + OSK_PROPERTY + newline
            + text[insert_at:])
    root = list(re.finditer(r"(?m)^[ \t]*QRootScreen[ \t]*\{", text))[0]
    end = block_end(text, root.start())
    region = text[root.start():end]
    found = []
    for offset, depth, comment_line, code_line in line_depths(region):
        if depth != 1 or not code_line.strip():
            continue
        if re.match(r"^[ \t]*isEnable\s*:", comment_line):
            found.append((offset, comment_line))
    if len(found) != 1:
        raise SystemExit(
            "the root QRootScreen must have exactly one isEnable property")
    offset, comment_line = found[0]
    line = region[offset:offset + len(comment_line)]
    ending = line[len(line.rstrip("\r\n")):]
    pattern = re.compile(
        r"^([ \t]*)isEnable:[ \t]*!AppHomeModel\.sysPopupShowing[ \t]*$")
    match = pattern.match(comment_line.rstrip("\r\n"))
    if not match:
        raise SystemExit(
            "the root isEnable binding is not the expected stock form: "
            f"{comment_line.strip()!r}")
    replacement = (f"{match.group(1)}isEnable: !AppHomeModel.sysPopupShowing"
                   f" || scourgeTerminalOsk{ending}")
    start = root.start() + offset
    return text[:start] + replacement + text[start + len(line):]


def main() -> int:
    if len(sys.argv) != 3:
        print(__doc__, file=sys.stderr)
        return 2
    src, dst = Path(sys.argv[1]), Path(sys.argv[2])
    if MARKER in src.read_text(encoding="utf-8"):
        print(f"{src}: already patched", file=sys.stderr)
        return 1
    text = src.read_text(encoding="utf-8")
    text = insert_overlay(insert_tiles(text))
    text = add_osk_exemption(text)
    text = qml_layout.normalize(text)
    if not re.search(r"\bid:\s*scourgeTile1\b", text):
        raise SystemExit("SCOURGE tile was not inserted")
    if "scourgeTerminalOsk" not in text or "onTerminalOskActiveChanged" not in text:
        raise SystemExit("SCOURGE OSK exemption was not inserted")
    dst.write_text(text, encoding="utf-8")
    print(f"patched: {dst}")
    return 0


if __name__ == "__main__":
    sys.exit(main())
