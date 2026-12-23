#!/usr/bin/env python3
# SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
# SPDX-License-Identifier: AGPL-3.0-only
"""Build a hash-pinned Weather schema-2 bundle from first-party sources."""
from __future__ import annotations

import argparse
import hashlib
import json
import os
from pathlib import Path
import shutil
import subprocess
import tempfile

ROOT = Path(__file__).resolve().parent
VERSION = "0.2.3"
FILES = (
    ("bin/scourge-weather", "/app/share/scourge/packages/weather/bin/scourge-weather", 0o755),
    ("WeatherPage.qml", "/app/share/scourge/packages/weather/WeatherPage.qml", 0o644),
    ("qml/AppHomeScreen/qml_eco3.0/HomeScreen/scourge-packages/weather/Page.qml",
     "/app/share/AppHomeScreen/qml_eco3.0/HomeScreen/scourge-packages/weather/Page.qml", 0o644),
    ("qml/AppHomeScreen/qml_eco3.0/component/scourge-packages/weather/Tile.qml",
     "/app/share/AppHomeScreen/qml_eco3.0/component/scourge-packages/weather/Tile.qml", 0o644),
    ("systemd/weather.service", "/etc/systemd/system/weather.service", 0o644),
    ("assets/weather_icon_n.svg", "/app/share/AppHomeScreen/qml_eco3.0/component/scourge-packages/weather/assets/weather_icon_n.svg", 0o644),
)


def sha(path: Path) -> str:
    return hashlib.sha256(path.read_bytes()).hexdigest()


def build(output: Path, go: str) -> dict:
    """Build in a fresh output directory; never recursively delete user paths."""
    output = output.expanduser().absolute()
    if output.exists() or output.is_symlink():
        raise FileExistsError(f"output must be a new directory: {output}")
    output.parent.mkdir(parents=True, exist_ok=True)
    with tempfile.TemporaryDirectory(prefix="scourge-weather-") as temp:
        stage = Path(temp) / "payload"
        for directory in ("bin", "systemd", "assets", "qml/AppHomeScreen/qml_eco3.0/HomeScreen/scourge-packages/weather",
                          "qml/AppHomeScreen/qml_eco3.0/component/scourge-packages/weather"):
            (stage / directory).mkdir(parents=True, exist_ok=True)
        subprocess.run([go, "build", "-buildvcs=false", "-trimpath", "-ldflags=-s -w", "-o", str(stage / "bin/scourge-weather"), "."],
                       cwd=ROOT / "backend", env={**os.environ, "CGO_ENABLED": "0", "GOOS": "linux", "GOARCH": "amd64"}, check=True)
        shutil.copyfile(ROOT / "ui/WeatherPage.qml", stage / "WeatherPage.qml")
        shutil.copyfile(ROOT / "artifacts/systemd/weather.service", stage / "systemd/weather.service")
        shutil.copyfile(ROOT / "artifacts/assets/weather/weather_icon_n.svg", stage / "assets/weather_icon_n.svg")
        shutil.copyfile(ROOT / "package/HomeScreen/qml_eco3.0/HomeScreen/scourge-packages/weather/Page.qml",
                        stage / "qml/AppHomeScreen/qml_eco3.0/HomeScreen/scourge-packages/weather/Page.qml")
        shutil.copyfile(ROOT / "package/component/scourge-packages/weather/Tile.qml",
                        stage / "qml/AppHomeScreen/qml_eco3.0/component/scourge-packages/weather/Tile.qml")
        payload, files = [], []
        for rel, destination, mode in FILES:
            path = stage / rel
            digest, size = sha(path), path.stat().st_size
            payload.append({"path": rel, "sha256": digest, "size": size})
            files.append({"payload": rel, "destination": destination, "sha256": digest,
                          "size": size, "mode": mode, "uid": 0, "gid": 0,
                          "prior": {"kind": "absent"}})
        # Main's UiTile schema owns an optional qml_generation defaulting to 1;
        # omitting it keeps this bundle compatible with the branch base and
        # publishes generation 1 through the adapter registry.
        manifest = {
            "schema": 2, "id": "weather", "version": VERSION, "class": "app", "scope": "package",
            "lineage": "scourge.weather", "display_name": "Weather",
            "description": "Open-Meteo forecasts for vehicle GPS or a manually selected city.",
            "firmware": ["NE_E.EUR.S5W_L.001.001.260128"], "arch": ["x86_64"], "manager_min": "0.8.0",
            "protected": False, "removable": True, "requires_reboot": False, "default_install": False,
            "payload": payload, "files": files, "operations": [],
            "services": [{"unit": "weather.service", "enable": True, "start": "try",
                          "listen": [{"protocol": "tcp", "address": "127.0.0.1", "port": 48768, "scope": "loopback"}]}],
            "permissions": {"micom": []}, "data": [], "adopt": [],
            "relations": {"provides": [], "requires": [{"name": "scourge.proxy", "version": 1}], "conflicts": [], "replaces": []},
            "system_changes": [],
            "ui": {"tiles": [{"tile_id": "weather", "order": 60, "display_name": "Weather",
                               "tile_qml": "scourge-packages/weather/Tile.qml",
                               "page_qml": "scourge-packages/weather/Page.qml",
                               "icon": "scourge-packages/weather/assets/weather_icon_n.svg", "allow_driving": False}],
                   "contributions": []},
            "validation": {"level": "offline-only", "facets": ["host tests", "QML offscreen", "bundle contract", "manager plan", "vendor Qt 5.4 VM smoke"]},
        }
        stage_out = Path(temp) / "bundle"
        stage_out.mkdir()
        shutil.copytree(stage, stage_out / "payload")
        (stage_out / "manifest.json").write_text(json.dumps(manifest, indent=2) + "\n", encoding="utf-8")
        output.mkdir()
        shutil.copytree(stage_out / "payload", output / "payload")
        shutil.copyfile(stage_out / "manifest.json", output / "manifest.json")
    return manifest


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--out", type=Path, required=True)
    parser.add_argument("--go", default=os.environ.get("GO", "go"))
    args = parser.parse_args()
    manifest = build(args.out, args.go)
    print(f"built source bundle {manifest['id']} {manifest['version']} at {args.out}")


if __name__ == "__main__":
    main()
