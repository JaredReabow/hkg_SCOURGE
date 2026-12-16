#!/usr/bin/env python3
# SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
# SPDX-License-Identifier: AGPL-3.0-only
"""Offline contract checks for the netbridge schema-2 package and page."""
from __future__ import annotations

import hashlib
import json
import re
import subprocess
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
REPO = ROOT.parents[1]
PAGE_ARTIFACT = (REPO / "packages/scourge-ui/artifacts/qml/AppHomeScreen/"
                 "qml_eco3.0/HomeScreen/scourge-packages/netbridge/Page.qml")
HOST_PAGE = (REPO / "packages/scourge-ui/artifacts/qml/AppHomeScreen/"
             "qml_eco3.0/HomeScreen/scourge-packages/networking/Page.qml")


def sha(path: Path) -> str:
    return hashlib.sha256(path.read_bytes()).hexdigest()


def main() -> int:
    manifest = json.loads((ROOT / "manifest.json").read_text(encoding="utf-8"))
    errors: list[str] = []
    if manifest.get("schema") != 2:
        errors.append("manifest schema is not 2")
    if manifest.get("id") != "netbridge":
        errors.append("manifest id is not netbridge")
    if manifest.get("lineage") != "scourge.netbridge":
        errors.append("manifest lineage is not scourge.netbridge")
    if manifest.get("class") != "app" or manifest.get("scope") != "package":
        errors.append("manifest class/scope is not app/package")
    if manifest.get("version") != "0.1.4":
        errors.append("manifest version is not 0.1.4")
    if manifest.get("services") != [{
        "unit": "netbridge-daemon.service",
        "enable": True,
        "start": "try",
        "listen": [{
            "protocol": "tcp", "address": "127.0.0.1", "port": 8097,
            "scope": "loopback",
        }],
    }]:
        errors.append("service/listen contract differs from loopback 8097")
    if manifest.get("data") != [{"path": "/rw_data/netbridge",
                                 "purge_on_remove": False}]:
        errors.append("data path is not /rw_data/netbridge")
    if manifest.get("ui", {}).get("tiles") != []:
        errors.append("netbridge must not register a Home Screen tile")
    requires = {(r["name"], r["version"]) for r in
                manifest.get("relations", {}).get("requires", [])}
    if requires != {("ui.host.network", 1)}:
        errors.append(f"requires contract differs: {requires}")
    if manifest.get("system_changes") != [{"kind": "home-ui-refresh"}]:
        errors.append("missing home-ui-refresh system change")

    payload = {p["path"]: p for p in manifest.get("payload", [])}
    files = {f["payload"]: f for f in manifest.get("files", [])}
    expected_paths = {
        "bin/netbridge_daemon":
            "/app/share/scourge/packages/netbridge/bin/netbridge_daemon",
        "systemd/netbridge-daemon.service":
            "/etc/systemd/system/netbridge-daemon.service",
        "qml/AppHomeScreen/qml_eco3.0/HomeScreen/scourge-packages/netbridge/Page.qml":
            "/app/share/AppHomeScreen/qml_eco3.0/HomeScreen/scourge-packages/netbridge/Page.qml",
    }
    if set(payload) != set(expected_paths) or set(files) != set(expected_paths):
        errors.append("unexpected payload/file set")
    for key, dest in expected_paths.items():
        if key in files and files[key]["destination"] != dest:
            errors.append(f"{key}: destination mismatch")
        if key in files and files[key].get("prior") != {"kind": "absent"}:
            errors.append(f"{key}: committed manifest must be fresh-install prior absent")
        staged = ROOT / "out/usb/payload" / key
        if staged.is_file():
            digest = sha(staged)
            if key in payload and payload[key]["sha256"] != digest:
                errors.append(f"{key}: payload sha mismatch")
            if key in files and files[key]["sha256"] != digest:
                errors.append(f"{key}: file sha mismatch")
    if "qml/AppHomeScreen/qml_eco3.0/HomeScreen/scourge-packages/netbridge/Page.qml" in payload:
        page_key = "qml/AppHomeScreen/qml_eco3.0/HomeScreen/scourge-packages/netbridge/Page.qml"
        if payload[page_key]["sha256"] != sha(PAGE_ARTIFACT):
            errors.append("manifest page hash does not match scourge-ui artifact")

    page = PAGE_ARTIFACT.read_text(encoding="utf-8")
    for needle in (
        "SPDX-License-Identifier: AGPL-3.0-only",
        "function open()", "function close()",
        "property bool requested: false",
        "file:///rw_data/netbridge/ports.json",
        "file:///rw_data/netbridge/status.json",
        "X-Netbridge-App",
        "\"Pi Netbridge\"",
        "netbridgeStatusPill",
    ):
        if needle not in page:
            errors.append(f"Page.qml missing {needle!r}")
    for forbidden in ("systemctl", "opi-car-net", "function loadAccount"):
        if forbidden in page:
            errors.append(f"Page.qml must not contain {forbidden!r}")
    host = HOST_PAGE.read_text(encoding="utf-8")
    if re.search(r'\{\s*id:\s*"netbridge"[^}]*package:\s*"netbridge"',
                 host) is None:
        errors.append("Networking host catalog is missing the netbridge entry")

    if errors:
        print("\n".join(errors))
        return 1

    def build(*args: str) -> dict:
        proc = subprocess.run(
            ["sh", str(ROOT / "scripts/build_bundle.sh"), *args],
            capture_output=True, text=True,
        )
        if proc.returncode != 0:
            raise SystemExit(proc.stderr or proc.stdout)
        return json.loads((ROOT / "out/bundle/netbridge/manifest.json").read_text())

    fresh = build()
    if fresh != manifest:
        raise SystemExit("fresh bundle manifest differs from committed manifest")
    for flag, page_prior, daemon_prior in (
        ("--upgrade-0.1.0",
         "217c89dd9626d2cb7cdb384c358f51d29c8057293c5abdf55f5188c2e7e3f3e8",
         "8493bb6697c6b60cf57aac38fe8bc1607d7526e8d2cbc7f4bbe12a3acac904e1"),
        ("--upgrade-0.1.1",
         "c09b115ecb5b72495b38842d044f7cacd914c76b060bc4956d7f4d0d7423201c",
         "8493bb6697c6b60cf57aac38fe8bc1607d7526e8d2cbc7f4bbe12a3acac904e1"),
        ("--upgrade-0.1.2",
         "c09b115ecb5b72495b38842d044f7cacd914c76b060bc4956d7f4d0d7423201c",
         "804c22e008d94c859e849406844d4ac104fa2a7ab0bf199414273a81e11bf965"),
        ("--upgrade-0.1.3",
         "c09b115ecb5b72495b38842d044f7cacd914c76b060bc4956d7f4d0d7423201c",
         "ebf859b13321dfecbc0e3f903f2ab0e1a5e3ca5d385af505fd8716513ed25c42"),
    ):
        upgrade = build(flag)
        got = {f["payload"]: f.get("prior") for f in upgrade["files"]}
        want = {
            "bin/netbridge_daemon":
                {"kind": "sha256", "value": daemon_prior},
            "systemd/netbridge-daemon.service":
                {"kind": "sha256", "value":
                 "5e2565a760fb8be146ffa45e4c516238a7df7183acb90f86862a9d010d986ef4"},
            "qml/AppHomeScreen/qml_eco3.0/HomeScreen/scourge-packages/netbridge/Page.qml":
                {"kind": "sha256", "value": page_prior},
        }
        if got != want:
            raise SystemExit(f"{flag} upgrade bundle priors differ: {got}")
    build()
    print("PASS: netbridge manifest, payload and Page.qml contract (+ fresh/upgrade bundles)")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
