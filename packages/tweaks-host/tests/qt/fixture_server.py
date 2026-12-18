#!/usr/bin/env python3
# SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
# SPDX-License-Identifier: AGPL-3.0-only
"""Loopback fixture for the Tweaks page Qt test.

Serves the shipped `ui/contributions.json` descriptors as one manager-shaped
registry, the core's `/control/<id>` reads and the `/v1/apply` bridge so the
page under test runs against the real descriptor data without a manager or a
core. This is test scaffolding only: it proves the host QML, not the manager,
the bridge or a car install.
"""
from __future__ import annotations

import argparse
import copy
import json
import socket
import sys
import threading
import time
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path
from urllib.parse import parse_qs, urlparse

STATE_LOCK = threading.Lock()
VALUES: dict[str, object] = {}
DEFAULTS: dict[str, object] = {}
KNOWN_IDS: set[str] = set()
REQUESTS: list[dict] = []
# Deliberately distinct: the manager handshake checks the registry generation,
# while the core's /control read revision is its own counter. A page that sends
# the core revision must fail here instead of passing by coincidence.
REGISTRY_REVISION = "fixture-registry-1"
CORE_REVISION = "core-rev-1"


ZONES: list = []
DLT_DESCRIPTOR: dict | None = None
DLT_SELECTED = "SYS:MGR"
DLT_CONTEXTS = [
    {
        "id": "SYS:MGR",
        "label": "SYS:MGR — Context of main dlt system manager",
        "desc": "Context of main dlt system manager",
        "trace": "off",
        "footprint": "Log footprint: 150 B in 3 messages (32 files sampled)",
    },
    {
        "id": "SYS:AP2",
        "label": "SYS:AP2 — Secondary context",
        "desc": "Secondary context",
        "trace": "on",
        "footprint": "Log footprint: 80 B in 1 messages (32 files sampled)",
    },
]
DLT_INITIAL_LEVELS = {"SYS:MGR": 3, "SYS:AP2": 5}
DLT_LEVELS = dict(DLT_INITIAL_LEVELS)
DLT_LEVEL_LABELS = {
    0: "Off", 1: "Fatal", 2: "Error", 3: "Warning",
    4: "Info", 5: "Debug", 6: "Verbose",
}


def select_descriptor() -> dict:
    return {
        "contract": "ui.contributions@1",
        "schema": 1,
        "host": "tweaks",
        "host_abi": "ui.host.tweaks@1",
        "package": "tweaks-fixture",
        "type": "control",
        "controls": [{
            "id": "fixture.select",
            "kind": "select",
            "title": "Fixture select",
            "description": "Test-only select control for the picker test.",
            "group": "Fixture",
            "order": 50,
            "default": "a",
            "allow_driving": True,
            "options": [
                {"id": "a", "label": "Option A"},
                {"id": "b", "label": "Option B"},
            ],
            "apply": {"kind": "http", "service": "tweaks-core"},
        }],
    }


def short_descriptor() -> dict:
    return {
        "contract": "ui.contributions@1",
        "schema": 1,
        "host": "tweaks",
        "host_abi": "ui.host.tweaks@1",
        "package": "tweaks-fixture",
        "type": "control",
        "controls": [{
            "id": "fixture.short",
            "kind": "toggle",
            "title": "Fixture short",
            "description": "One-row registry for the scrollbar check.",
            "group": "Fixture",
            "order": 10,
            "default": True,
            "allow_driving": True,
            "apply": {"kind": "http", "service": "tweaks-core"},
        }],
    }


def multipkg_descriptor() -> dict:
    return {
        "contract": "ui.contributions@1",
        "schema": 1,
        "host": "tweaks",
        "host_abi": "ui.host.tweaks@1",
        "package": "tweaks-fixture",
        "type": "control",
        "controls": [{
            "id": "fixture.multipkg",
            "kind": "toggle",
            "title": "Fixture multi-package",
            "description": "Second package in the Night mode group.",
            "group": "Night mode",
            "order": 90,
            "default": True,
            "allow_driving": True,
            "apply": {"kind": "http", "service": "tweaks-core"},
        }],
    }


def unknown_descriptor() -> dict:
    return {
        "contract": "ui.contributions@1",
        "schema": 1,
        "host": "tweaks",
        "host_abi": "ui.host.tweaks@1",
        "package": "tweaks-fixture",
        "type": "control",
        "controls": [{
            "id": "fixture.unknown",
            "kind": "mystery",
            "title": "Fixture unknown kind",
            "description": "Test-only control with no shipped delegate.",
            "group": "Fixture",
            "order": 60,
            "default": True,
            "allow_driving": True,
            "apply": {"kind": "http", "service": "tweaks-core"},
        }],
    }


def load_registry(paths: list[Path]) -> dict:
    descriptors = []
    for path in paths:
        descriptor = json.loads(path.read_text(encoding="utf-8"))
        descriptors.append(descriptor)
        for control in descriptor.get("controls", []):
            KNOWN_IDS.add(control["id"])
            if "default" in control:
                VALUES[control["id"]] = control["default"]
                DEFAULTS[control["id"]] = control["default"]
    return {
        "contract": "ui.contributions@1",
        "schema": 1,
        "host": "tweaks",
        "state_revision": REGISTRY_REVISION,
        "descriptors": descriptors,
        "tombstones": [],
    }


def dlt_read_payload(control_id: str) -> dict:
    if control_id == "dlt.context":
        context = next(c for c in DLT_CONTEXTS if c["id"] == DLT_SELECTED)
        level = DLT_LEVELS[DLT_SELECTED]
        metadata = (
            "%s — %s\nLevel: %s (%d), trace: %s\n%s"
            % (context["id"], context["desc"],
               DLT_LEVEL_LABELS.get(level, "Unknown"), level,
               context["trace"], context["footprint"])
        )
        return {
            "ok": True,
            "id": "dlt.context",
            "value": DLT_SELECTED,
            "state_revision": CORE_REVISION,
            "core_rev": CORE_REVISION,
            "options": [{"id": c["id"], "label": c["label"]}
                        for c in DLT_CONTEXTS],
            "metadata": metadata,
        }
    level = DLT_LEVELS[DLT_SELECTED]
    return {
        "ok": True,
        "id": "dlt.level",
        "value": level,
        "state_revision": CORE_REVISION,
        "core_rev": CORE_REVISION,
    }


def apply_payload(body: object, method: str) -> tuple[int, dict]:
    """Apply one POST body or GET payload exactly like the fixture bridge.

    Keeping POST and GET on one path proves the page's status-0 fallback sends
    the same JSON and reaches the same value/action semantics.
    """
    global REGISTRY_REVISION, DLT_SELECTED
    if not isinstance(body, dict) or body.get("host") != "tweaks":
        return 400, {"ok": False, "error": "bad-host"}
    control_id = body.get("id")
    if not isinstance(control_id, str) or control_id not in KNOWN_IDS:
        return 404, {"ok": False, "error": "unknown"}
    with STATE_LOCK:
        REQUESTS.append(dict(body, method=method))
        if str(body.get("state_revision", "")) != str(REGISTRY_REVISION):
            return 409, {"ok": False, "error": "stale-revision"}
        suffix = int(REGISTRY_REVISION.rsplit("-", 1)[-1]) + 1
        REGISTRY_REVISION = "fixture-registry-%d" % suffix
        if "value" in body:
            if control_id == "dlt.context":
                value = body["value"]
                if value not in {c["id"] for c in DLT_CONTEXTS}:
                    return 400, {"ok": False, "error": "invalid-value"}
                DLT_SELECTED = value
                return 200, {
                    "ok": True,
                    "id": control_id,
                    "value": DLT_SELECTED,
                    "status": "applied",
                    "state_revision": REGISTRY_REVISION,
                    "core_rev": CORE_REVISION,
                }
            if control_id == "dlt.level":
                try:
                    level = int(str(body["value"]))
                except ValueError:
                    return 400, {"ok": False, "error": "invalid-value"}
                if not 0 <= level <= 6:
                    return 400, {"ok": False, "error": "invalid-value"}
                DLT_LEVELS[DLT_SELECTED] = level
                return 200, {
                    "ok": True,
                    "id": control_id,
                    "value": level,
                    "status": "applied",
                    "state_revision": REGISTRY_REVISION,
                    "core_rev": CORE_REVISION,
                }
            VALUES[control_id] = body["value"]
            return 200, {
                "ok": True,
                "id": control_id,
                "value": VALUES[control_id],
                "status": "applied",
                "state_revision": REGISTRY_REVISION,
                "core_rev": CORE_REVISION,
            }
        if body.get("run") is True:
            return 200, {
                "ok": True,
                "id": control_id,
                "status": "ran",
                "state_revision": REGISTRY_REVISION,
                "core_rev": CORE_REVISION,
            }
        return 400, {"ok": False, "error": "no-value-or-run"}


class Handler(BaseHTTPRequestHandler):
    registry: dict = {}

    def log_message(self, fmt: str, *args) -> None:
        sys.stderr.write("fixture: " + fmt % args + "\n")

    def send_json(self, status: int, payload: object) -> None:
        body = json.dumps(payload).encode("utf-8")
        self.send_response(status)
        self.send_header("Content-Type", "application/json")
        self.send_header("Content-Length", str(len(body)))
        self.end_headers()
        self.wfile.write(body)

    def send_raw(self, status: int, body: str) -> None:
        data = body.encode("utf-8")
        self.send_response(status)
        self.send_header("Content-Type", "application/json")
        self.send_header("Content-Length", str(len(data)))
        self.end_headers()
        self.wfile.write(data)

    def do_GET(self) -> None:
        global REGISTRY_REVISION, CORE_REVISION
        parsed = urlparse(self.path)
        path = parsed.path
        query = parsed.query
        if path == "/registry/tweaks.json":
            if "case=slow" in query:
                time.sleep(1.2)
            if "case=missing" in query:
                self.send_json(404, {"error": "missing"})
                return
            if "case=invalid" in query:
                self.send_raw(200, "{")
                return
            if "case=empty" in query:
                document = dict(self.registry)
                document["descriptors"] = []
                self.send_json(200, document)
                return
            if "case=revision2" in query:
                document = dict(self.registry)
                document["state_revision"] = "fixture-registry-2"
                self.send_json(200, document)
                return
            if "case=dlt" in query:
                if DLT_DESCRIPTOR is None:
                    self.send_json(500, {"error": "no dlt descriptor"})
                    return
                document = copy.deepcopy(self.registry)
                document["descriptors"] = [copy.deepcopy(DLT_DESCRIPTOR)]
                document["state_revision"] = REGISTRY_REVISION
                self.send_json(200, document)
                return
            if "case=select" in query:
                document = copy.deepcopy(self.registry)
                document["descriptors"].append(select_descriptor())
                document["state_revision"] = REGISTRY_REVISION
                with STATE_LOCK:
                    KNOWN_IDS.add("fixture.select")
                    VALUES.setdefault("fixture.select", "a")
                self.send_json(200, document)
                return
            if "case=unknown" in query:
                document = copy.deepcopy(self.registry)
                document["descriptors"].append(unknown_descriptor())
                with STATE_LOCK:
                    KNOWN_IDS.add("fixture.unknown")
                    VALUES.setdefault("fixture.unknown", True)
                    DEFAULTS.setdefault("fixture.unknown", True)
                self.send_json(200, document)
                return
            if "case=short" in query:
                document = copy.deepcopy(self.registry)
                document["descriptors"] = [short_descriptor()]
                with STATE_LOCK:
                    KNOWN_IDS.add("fixture.short")
                    VALUES.setdefault("fixture.short", True)
                    DEFAULTS.setdefault("fixture.short", True)
                self.send_json(200, document)
                return
            if "case=multipkg" in query:
                document = copy.deepcopy(self.registry)
                document["descriptors"].append(multipkg_descriptor())
                with STATE_LOCK:
                    KNOWN_IDS.add("fixture.multipkg")
                    VALUES.setdefault("fixture.multipkg", True)
                    DEFAULTS.setdefault("fixture.multipkg", True)
                self.send_json(200, document)
                return
            if "case=actionsonly" in query:
                document = copy.deepcopy(self.registry)
                trimmed = []
                for descriptor in document["descriptors"]:
                    actions = [c for c in descriptor.get("controls", [])
                               if c.get("kind") == "action"]
                    if actions:
                        descriptor["controls"] = actions
                        trimmed.append(descriptor)
                document["descriptors"] = trimmed
                self.send_json(200, document)
                return
            if "case=longconfirm" in query:
                document = copy.deepcopy(self.registry)
                for descriptor in document["descriptors"]:
                    for control in descriptor.get("controls", []):
                        if control["id"] == "night-mode.identify-front":
                            control["confirm"] = (
                                "Review this deliberately long confirmation "
                                "text before continuing. " * 16).strip()
                self.send_json(200, document)
                return
            document = dict(self.registry)
            document["state_revision"] = REGISTRY_REVISION
            self.send_json(200, document)
            return
        if path == "/packages/tweaks-auto-dst/ui/zones.json":
            self.send_json(200, ZONES)
            return
        if path in ("/v1/apply", "/v1/apply-drop"):
            params = parse_qs(parsed.query)
            raw_payload = params.get("payload", [""])[0]
            if not raw_payload:
                self.send_json(400, {"ok": False,
                                     "error": "payload required"})
                return
            try:
                body = json.loads(raw_payload)
            except (UnicodeDecodeError, json.JSONDecodeError):
                self.send_json(400, {"ok": False, "error": "invalid-json"})
                return
            status, payload = apply_payload(body, "GET")
            self.send_json(status, payload)
            return
        if path == "/reset":
            global DLT_SELECTED
            with STATE_LOCK:
                VALUES.clear()
                VALUES.update(DEFAULTS)
                REQUESTS.clear()
                REGISTRY_REVISION = "fixture-registry-1"
                CORE_REVISION = "core-rev-1"
                DLT_SELECTED = "SYS:MGR"
                DLT_LEVELS.clear()
                DLT_LEVELS.update(DLT_INITIAL_LEVELS)
            self.send_json(200, {"reset": True})
            return
        if path.startswith("/slow/control/"):
            time.sleep(1.0)
            control_id = path[len("/slow/control/"):]
            with STATE_LOCK:
                if control_id not in VALUES:
                    self.send_json(404, {"ok": False, "error": "unknown"})
                    return
                self.send_json(200, {
                    "ok": True,
                    "id": control_id,
                    "value": VALUES[control_id],
                    "state_revision": CORE_REVISION,
                    "core_rev": CORE_REVISION,
                })
            return
        if path.startswith("/control/"):
            control_id = path[len("/control/"):]
            with STATE_LOCK:
                if (DLT_DESCRIPTOR is not None and
                        control_id in ("dlt.context", "dlt.level")):
                    self.send_json(200, dlt_read_payload(control_id))
                    return
                if control_id not in VALUES:
                    self.send_json(404, {"ok": False, "error": "unknown"})
                    return
                self.send_json(200, {
                    "ok": True,
                    "id": control_id,
                    "value": VALUES[control_id],
                    "state_revision": CORE_REVISION,
                    "core_rev": CORE_REVISION,
                })
            return
        if path == "/state":
            with STATE_LOCK:
                self.send_json(200, {"values": VALUES,
                                     "revision": REGISTRY_REVISION,
                                     "requests": REQUESTS})
            return
        self.send_json(404, {"ok": False, "error": "not found"})

    def do_POST(self) -> None:
        length = int(self.headers.get("Content-Length", "0"))
        raw = self.rfile.read(length) if length else b""
        if self.path.startswith("/v1/apply-fail"):
            self.send_json(503, {"ok": False, "error": "bridge unavailable"})
            return
        if self.path == "/v1/apply-drop":
            # Simulate the car's QML failure mode: the TCP connection closes
            # without an HTTP response, which Qt reports as XHR status 0.
            with STATE_LOCK:
                REQUESTS.append({"method": "POST",
                                 "path": "/v1/apply-drop",
                                 "dropped": True})
            self.close_connection = True
            try:
                self.connection.shutdown(socket.SHUT_RDWR)
            except OSError:
                pass
            self.connection.close()
            return
        if self.path != "/v1/apply":
            self.send_json(404, {"ok": False, "error": "not found"})
            return
        try:
            body = json.loads(raw.decode("utf-8"))
        except (UnicodeDecodeError, json.JSONDecodeError):
            self.send_json(400, {"ok": False, "error": "invalid-json"})
            return
        status, payload = apply_payload(body, "POST")
        self.send_json(status, payload)


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--port-file", required=True)
    parser.add_argument("--descriptors", nargs="+", required=True)
    parser.add_argument("--zones", required=True)
    parser.add_argument("--dlt-descriptor")
    args = parser.parse_args()
    global DLT_DESCRIPTOR
    if args.dlt_descriptor:
        DLT_DESCRIPTOR = json.loads(
            Path(args.dlt_descriptor).read_text(encoding="utf-8"))
    ZONES.extend(json.loads(Path(args.zones).read_text(encoding="utf-8")))
    # Test-only long IANA alias for the elision check; not a product catalog.
    ZONES.append("America/Argentina/ComodRivadavia_Test_Only_Very_Long_Zone")
    # A long region for the selected-zone scroll/elision checks.
    for index in range(20):
        ZONES.append("Test/Zone%02d" % index)
    Handler.registry = load_registry([Path(p) for p in args.descriptors])
    if DLT_DESCRIPTOR is not None:
        for control in DLT_DESCRIPTOR.get("controls", []):
            KNOWN_IDS.add(control["id"])
    server = ThreadingHTTPServer(("127.0.0.1", 0), Handler)
    server.daemon_threads = True
    base = "http://127.0.0.1:%d" % server.server_address[1]
    Path(args.port_file).write_text(base, encoding="utf-8")
    print("fixture listening on " + base, file=sys.stderr)
    try:
        server.serve_forever()
    except KeyboardInterrupt:
        pass
    return 0


if __name__ == "__main__":
    sys.exit(main())
