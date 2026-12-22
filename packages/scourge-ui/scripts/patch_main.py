#!/usr/bin/env python3
# SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
# SPDX-License-Identifier: AGPL-3.0-only
"""Let the SCOURGE root shell keep its controls usable while the stock OSK is up.

Usage: patch_main.py <stock-main.qml> <output.qml>

The stock `dimBG` Rectangle sits at z: 4 above the content loaders and hides
only `sysPopupShowing`, with a full-screen input-swallowing MouseArea. When the
stock on-screen keyboard raises that property, the terminal page survives but
its Hide/Show KB and Send buttons would sit behind `dimBG`. The Advanced host
exposes `scourgeTerminalOsk` (the root shell command field active with the OSK);
this patcher hides `dimBG` only for that state and fails closed on any other
stock variant.
"""
import re
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parents[3]
sys.path.insert(0, str(ROOT / "packages" / "common"))
import qml_layout  # noqa: E402

def loader_has_osk(name: str) -> str:
    return (
        f"({name} !== null && {name} !== undefined"
        f" && {name}.item !== null && {name}.item !== undefined"
        f" && typeof {name}.item.scourgeTerminalOsk !== \"undefined\""
        f" && {name}.item.scourgeTerminalOsk === true)"
    )


# Stock switch_current_loader() leaves current_loader pointing at the hidden
# (unloaded) loader after a transition, so inspect both content loaders.
VISIBLE_EXPR = (
    "AppHomeModel.sysPopupShowing && !("
    + loader_has_osk("loader_1") + " || " + loader_has_osk("loader_2") + ")"
)
TOKEN = re.compile(
    r'//[^\n]*|/\*.*?\*/|"(?:\\.|[^"\\])*"|\'(?:\\.|[^\'\\])*\'|[{}]', re.S)


def masked_lines(region: str):
    """Yield (offset, depth, comment_line, code_line) for real code lines."""
    comment_masked, code_masked = mask_views(region)
    depth = 0
    pos = 0
    for code_line in code_masked.splitlines(keepends=True):
        comment_line = comment_masked[pos:pos + len(code_line)]
        yield pos, depth, comment_line, code_line
        depth += code_line.count("{") - code_line.count("}")
        pos += len(code_line)


def dim_block(text: str) -> tuple[int, int]:
    id_pos = text.find("id: dimBG")
    if id_pos < 0:
        raise SystemExit("cannot find id: dimBG in the stock main.qml")
    rect_pos = text.rfind("Rectangle", 0, id_pos)
    if rect_pos < 0 or not re.match(r"Rectangle\s*\{",
                                    text[rect_pos:id_pos].lstrip()):
        raise SystemExit("cannot find the dimBG Rectangle block in main.qml")
    try:
        end = qml_layout.block_end(text, rect_pos)
    except ValueError as exc:
        raise SystemExit(f"malformed dimBG block in main.qml: {exc}")
    return rect_pos, end


def mask_views(region: str):
    """Return (comment_masked, code_masked) copies of region.

    comment_masked blanks comments only; code_masked blanks comments and
    strings. Both keep offsets and newlines so masked lines map 1:1.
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
    return "".join(comment), "".join(code)


def loader_ids(source: str) -> list[str]:
    """Collect ids declared directly inside real Loader { ... } objects."""
    _, code_masked = mask_views(source)
    ids = []
    for match in re.finditer(r"(?m)^[ \t]*Loader[ \t]*\{", code_masked):
        try:
            end = qml_layout.block_end(source, match.start())
        except ValueError as exc:
            raise SystemExit(f"malformed Loader block in main.qml: {exc}")
        block = source[match.start():end]
        for _, depth, comment_line, code_line in masked_lines(block):
            if depth != 1 or not code_line.strip():
                continue
            found = re.match(
                r"^[ \t]*id:[ \t]*([A-Za-z_][A-Za-z0-9_]*)\b", comment_line)
            if found:
                ids.append(found.group(1))
    return ids


def patch_dim_visible(text: str) -> tuple[str, bool]:
    start, end = dim_block(text)
    block = text[start:end]
    found = []
    for offset, depth, comment_line, code_line in masked_lines(block):
        if depth != 1 or not code_line.strip():
            continue
        if re.match(r"^[ \t]*visible[ \t]*:", comment_line):
            found.append((offset, comment_line))
    if len(found) != 1:
        raise SystemExit(
            "dimBG must have exactly one direct visible binding line in main.qml")
    offset, comment_line = found[0]
    match = re.match(
        r"^([ \t]*)visible:[ \t]*(.*?)[ \t]*$",
        comment_line.rstrip("\r\n"))
    if not match:
        raise SystemExit("malformed dimBG visible binding")
    value = match.group(2).strip()
    if value == VISIBLE_EXPR:
        return text, False
    if value != "AppHomeModel.sysPopupShowing":
        raise SystemExit(
            "dimBG visible binding is not the expected stock or SCOURGE form: "
            f"{value!r}")
    original = block[offset:offset + len(comment_line)]
    ending = original[len(original.rstrip("\r\n")):]
    replacement = f"{match.group(1)}visible: {VISIBLE_EXPR}{ending}"
    block = block[:offset] + replacement + block[offset + len(original):]
    return text[:start] + block + text[end:], True


def main() -> int:
    if len(sys.argv) != 3:
        print(__doc__, file=sys.stderr)
        return 2
    src, dst = Path(sys.argv[1]), Path(sys.argv[2])
    source = src.read_text(encoding="utf-8")
    ids = loader_ids(source)
    for loader in ("loader_1", "loader_2"):
        if ids.count(loader) != 1:
            raise SystemExit(
                f"main.qml must declare {loader} once on a Loader object "
                f"(found {ids.count(loader)})")
    text, changed = patch_dim_visible(source)
    if f"visible: {VISIBLE_EXPR}" not in text:
        raise SystemExit("main.qml patch did not apply")
    dst.write_text(text, encoding="utf-8")
    print(f"patched: {dst}" if changed else f"unchanged: {dst}")
    return 0


if __name__ == "__main__":
    sys.exit(main())
