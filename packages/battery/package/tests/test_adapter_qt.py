#!/usr/bin/env python3
# SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
# SPDX-License-Identifier: AGPL-3.0-only
"""Qt 6 offscreen gate for the Battery adapter QML.

This is host Qt 6, not the vendor Qt 5.4 runtime. It proves the adapter
contract, the page lifecycle and that the QML loads/paints with the vendor
singletons stubbed. The existing Battery preheat/model test body is reused
against the adapter Page.qml.
"""

from __future__ import annotations

import os
import shutil
import subprocess
import sys
import tempfile
from pathlib import Path

PACKAGE = Path(__file__).resolve().parents[1]
BATTERY = PACKAGE.parent
QT_OUT = Path("/tmp/opencode")


def _write(path: Path, text: str) -> None:
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text(text)


def _run(command: list[str], cwd: Path, env: dict[str, str] | None = None) -> None:
    result = subprocess.run(command, cwd=cwd, env=env, capture_output=True, text=True, errors="replace")
    if result.returncode != 0:
        raise SystemExit(
            f"command failed: {' '.join(command)}\n{result.stdout}\n{result.stderr}"
        )


def main() -> int:
    qmake = shutil.which("qmake6")
    if not qmake:
        print("SKIP: qmake6 (Qt 6) is not installed")
        return 0
    QT_OUT.mkdir(parents=True, exist_ok=True)
    with tempfile.TemporaryDirectory(prefix="battery-adapter-qt-", dir=QT_OUT) as tmp:
        root = Path(tmp)
        _write(root / "component/common/QText.qml",
               'import QtQuick 2.0\nText { property bool textBold: false }\n')
        _write(root / "component/common/Q_ThemeImage.qml",
               'import QtQuick 2.0\n'
               'Rectangle {\n'
               '    property string themeSource: ""\n'
               '    color: (typeof AppHomeModel !== "undefined"\n'
               '            && AppHomeModel.dayLightSuffix === "#GUI_DAY")\n'
               '           ? "#EDF2F5" : "#1d2731"\n'
               '}\n')
        (root / "component/scourge-packages/battery/assets").mkdir(parents=True)
        for name in ("battery_icon_n.png", "battery_icon_d.png"):
            shutil.copyfile(BATTERY / "artifacts/assets/battery" / name,
                            root / "component/scourge-packages/battery/assets" / name)
        for rel in (
            "component/scourge-packages/battery/Tile.qml",
            "component/scourge-packages/battery/BatterySwitch.qml",
            "HomeScreen/scourge-packages/battery/Page.qml",
        ):
            target = root / rel
            target.parent.mkdir(parents=True, exist_ok=True)
            shutil.copyfile(PACKAGE / rel, target)
        (root / "HomeScreen").mkdir(exist_ok=True)
        shutil.copyfile(BATTERY / "tests/qt/setup.cpp", root / "setup.cpp")
        shutil.copyfile(PACKAGE / "tests/qt/tst_adapter.qml", root / "tst_adapter.qml")

        # Reuse the Battery app's behavioral test body against the adapter page.
        preheat = (BATTERY / "tests/qt/tst_preheat.qml").read_text()
        preheat = preheat.replace('import "HomeScreen"',
                                  'import "HomeScreen/scourge-packages/battery"')
        preheat = preheat.replace("BatteryPage {", "Page {")
        _write(root / "tst_preheat_adapter.qml", preheat)

        _write(root / "test.pro",
               "QT += qmltest quick qml testlib\n"
               "CONFIG += testcase c++17\n"
               "SOURCES += setup.cpp\n"
               "TARGET = battery-adapter-test\n")
        _run([qmake, "test.pro"], root)
        _run(["make", "-s", "-j2"], root)
        env = dict(os.environ, QT_QPA_PLATFORM="offscreen",
                   QSG_RHI_BACKEND="software",
                   QT_QUICK_BACKEND="software")
        _run([str(root / "battery-adapter-test"), "-input", str(root)], root, env)
        for name in ("battery-adapter-page.png", "battery-adapter-page-day.png",
                     "battery-adapter-page-narrow.png",
                     "battery-adapter-page-narrow-night.png",
                     "battery-adapter-details.png", "battery-adapter-details-day.png",
                     "battery-adapter-page-cold.png",
                     "battery-adapter-page-charging.png",
                     "battery-adapter-tile.png"):
            path = QT_OUT / name
            if not path.is_file() or path.stat().st_size < 1000:
                raise SystemExit(f"missing/too-small render: {path}")
    print("PASS: Battery adapter QML offscreen contract + render")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
