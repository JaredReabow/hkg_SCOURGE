#!/usr/bin/env python3
# SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
# SPDX-License-Identifier: AGPL-3.0-only
"""Offline manager stub for the Networking QML host test.

Serves a small /packages JSON document on 127.0.0.1 so the offscreen Qt test
can exercise the real XMLHttpRequest path without a car or a live scourged.
The stub is test-only; it never touches package state.

    python3 manager_stub.py --port-file /tmp/manager.url
"""
from __future__ import annotations

import argparse
import json
import sys
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path
from urllib.parse import parse_qs, urlparse


def entry(package_id: str, title: str) -> dict[str, object]:
    return {
        "id": package_id,
        "version": "0.0.1",
        "display_name": title,
        "provenance": "test",
        "protected": False,
        "removable": True,
        "status": "ok",
    }


CASES: dict[str, bytes] = {
    # AirPlay plus the monolithic WiFi package (four top-level sections) and
    # an unrelated installed package.
    "two": json.dumps([
        entry("airplay", "AirPlay"),
        entry("wifi", "WiFi"),
        entry("battery", "Battery"),
    ]).encode(),
    # The old standalone CarPlay/SSH ids are not catalogued on the current
    # monolithic packaging; they must not duplicate the WiFi sections.
    "all": json.dumps([
        entry("airplay", "AirPlay"),
        entry("wifi", "WiFi"),
        entry("carplay", "CarPlay"),
        entry("ssh", "SSH"),
    ]).encode(),
    # WiFi package alone: the four sections without AirPlay.
    "wifi-only": json.dumps([
        entry("wifi", "WiFi"),
        entry("battery", "Battery"),
    ]).encode(),
    # Component package installed alongside the monolith: SSH must prefer it.
    "modular": json.dumps([
        entry("airplay", "AirPlay"),
        entry("wifi", "WiFi"),
        entry("networking-ssh", "Networking SSH"),
        entry("battery", "Battery"),
    ]).encode(),
    # Pi Netbridge plugin installed alongside AirPlay + WiFi: adds its tab.
    "netbridge": json.dumps([
        entry("airplay", "AirPlay"),
        entry("wifi", "WiFi"),
        entry("netbridge", "Pi Netbridge"),
    ]).encode(),
    # Manager is reachable, but no networking provider is installed.
    "empty": json.dumps([
        entry("battery", "Battery"),
        entry("sigfree", "Sigfree"),
    ]).encode(),
    # Hostile ids: only the exact "airplay" catalog id may survive.
    "hostile": json.dumps([
        entry("airplay", "AirPlay"),
        entry("../../evil", "Evil"),
        entry("../wifi", "Traversal"),
        entry("carplay/Page", "Slash"),
    ]).encode(),
    # A malformed answer must fail closed, not become an empty package list.
    "invalid": b"{not json",
}


class Handler(BaseHTTPRequestHandler):
    drop_component_requests = 0

    def do_GET(self) -> None:  # noqa: N802 - BaseHTTPRequestHandler API
        parsed = urlparse(self.path)
        if parsed.path != "/packages":
            self.send_error(404)
            return
        case = parse_qs(parsed.query).get("case", ["two"])[0]
        if case == "drop-component":
            Handler.drop_component_requests += 1
            rows = [entry("airplay", "AirPlay"), entry("wifi", "WiFi")]
            if Handler.drop_component_requests == 1:
                rows.insert(1, entry("networking-ssh", "Networking SSH"))
            body = json.dumps(rows).encode()
        else:
            body = CASES.get(case)
        if body is None:
            self.send_error(404)
            return
        self.send_response(200)
        self.send_header("Content-Type", "application/json")
        self.send_header("Content-Length", str(len(body)))
        self.end_headers()
        self.wfile.write(body)

    def log_message(self, fmt: str, *args: object) -> None:
        # Keep the test log focused on Qt results.
        return


def main() -> int:
    parser = argparse.ArgumentParser()
    parser.add_argument("--port-file", required=True,
                        help="write the base /packages URL here")
    args = parser.parse_args()

    server = ThreadingHTTPServer(("127.0.0.1", 0), Handler)
    server.daemon_threads = True
    host, port = server.server_address
    url = f"http://{host}:{port}/packages"
    Path(args.port_file).write_text(url + "\n", encoding="utf-8")
    print(url, flush=True)
    try:
        server.serve_forever()
    except KeyboardInterrupt:
        pass
    finally:
        server.server_close()
    return 0


if __name__ == "__main__":
    sys.exit(main())
