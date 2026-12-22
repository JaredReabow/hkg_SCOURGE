#!/usr/bin/env python3
# SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
# SPDX-License-Identifier: AGPL-3.0-only
"""Qt 6 offscreen contract tests for the Weather tile and packaged page.

The fixture HTTP server is loopback-only. The first response is fresh; later
responses are HTTP 200 with a complete stale forecast, matching the backend
contract required by vendor Qt 5.4 XMLHttpRequest. Settings are isolated in
the temporary XDG config directory. This is not a vendor Qt 5.4 test.
"""

from __future__ import annotations

from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
import json
import os
from pathlib import Path
import shutil
import subprocess
import tempfile
import threading

PACKAGE = Path(__file__).resolve().parents[1]
WEATHER = PACKAGE.parent
QT_OUT = Path("/tmp/opencode")

FRESH = {
    "source": "Open-Meteo forecast (open-meteo.com); independent public model data",
    "stale": False,
    "fetchedAt": "2026-12-22T00:00:00Z",
    "current": {
        "temperatureC": 21.4, "humidityPct": 61, "weatherCode": 3,
        "windKmh": 17.2, "observationTime": "2026-12-22T12:00:00+11:00",
    },
    "daily": [
        {"date": "2026-12-22", "minC": 15, "maxC": 24, "rainChancePct": 20},
        {"date": "2026-12-23", "minC": 16, "maxC": 25, "rainChancePct": 30},
        {"date": "2026-12-24", "minC": 14, "maxC": 22, "rainChancePct": 45},
    ],
}
STALE = dict(FRESH, stale=True, error="weather refresh unavailable; showing expired data")


class FixtureHandler(BaseHTTPRequestHandler):
    requests = 0

    def do_GET(self) -> None:
        type(self).requests += 1
        fresh = type(self).requests == 1
        body = json.dumps(FRESH if fresh else STALE).encode()
        self.send_response(200)
        self.send_header("Content-Type", "application/json")
        self.send_header("Content-Length", str(len(body)))
        self.end_headers()
        self.wfile.write(body)

    def log_message(self, format: str, *args: object) -> None:
        pass


def _write(path: Path, text: str) -> None:
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text(text)


def _run(command: list[str], cwd: Path, env: dict[str, str] | None = None) -> None:
    result = subprocess.run(command, cwd=cwd, env=env, capture_output=True, text=True, errors="replace")
    if result.returncode != 0:
        message = "command failed: " + " ".join(command)
        raise SystemExit(message + chr(10) + result.stdout + chr(10) + result.stderr)


def main() -> int:
    qmake = shutil.which("qmake6")
    if not qmake:
        print("SKIP: qmake6 (Qt 6) is not installed")
        return 0
    QT_OUT.mkdir(parents=True, exist_ok=True)
    FixtureHandler.requests = 0
    server = ThreadingHTTPServer(("127.0.0.1", 0), FixtureHandler)
    thread = threading.Thread(target=server.serve_forever, daemon=True)
    thread.start()
    try:
        with tempfile.TemporaryDirectory(prefix="weather-adapter-qt-", dir=QT_OUT) as tmp:
            root = Path(tmp)
            _write(root / "component/common/QText.qml", """import QtQuick 2.0
Text { property bool textBold: false }
""")
            _write(root / "component/common/Q_ThemeImage.qml", """import QtQuick 2.0
Rectangle { property string themeSource: ""; color: "#1d2731" }
""")
            for source, rel in (
                ("component/scourge-packages/weather/Tile.qml",
                 "component/scourge-packages/weather/Tile.qml"),
                ("HomeScreen/qml_eco3.0/HomeScreen/scourge-packages/weather/Page.qml",
                 "HomeScreen/scourge-packages/weather/Page.qml"),
            ):
                target = root / rel
                target.parent.mkdir(parents=True, exist_ok=True)
                shutil.copyfile(PACKAGE / source, target)

            page = (WEATHER / "ui/WeatherPage.qml").read_text()
            port = server.server_address[1]
            revised = page.replace("property int servicePort: 48768", f"property int servicePort: {port}")
            if revised == page:
                raise SystemExit("could not point the QML fixture at the loopback test server")
            _write(root / "WeatherPage.qml", revised)
            shutil.copyfile(PACKAGE / "tests/qt/setup.cpp", root / "setup.cpp")
            shutil.copyfile(PACKAGE / "tests/qt/tst_adapter.qml", root / "tst_adapter.qml")
            _write(root / "test.pro", """QT += qmltest quick qml testlib
CONFIG += testcase c++17
SOURCES += setup.cpp
TARGET = weather-adapter-test
""")
            _run([qmake, "test.pro"], root)
            _run(["make", "-s", "-j2"], root)
            env = dict(os.environ, QT_QPA_PLATFORM="offscreen",
                       QSG_RHI_BACKEND="software", QT_QUICK_BACKEND="software",
                       XDG_CONFIG_HOME=str(root / "xdg-config"))
            _run([str(root / "weather-adapter-test"), "-input", str(root)], root, env)
            if FixtureHandler.requests != 4:
                raise SystemExit(f"expected exactly 4 loopback requests, got {FixtureHandler.requests}")
        print("PASS: Weather tile/page offscreen lifecycle, fresh/stale HTTP, and 1920/1280 geometry")
        return 0
    finally:
        server.shutdown()
        server.server_close()
        thread.join()


if __name__ == "__main__":
    raise SystemExit(main())
