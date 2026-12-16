#!/usr/bin/env python3
# SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
# SPDX-License-Identifier: AGPL-3.0-only
"""Offline netbridge daemon stub for the Qt 6 page test (loopback only)."""
from __future__ import annotations

import argparse
import json
import sys
import time
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path
from urllib.parse import parse_qs, urlparse


class State:
    enabled = True
    mutations = 0
    forbidden = 0


def status() -> dict:
    now = int(time.time() * 1000)
    mode = "disabled" if not State.enabled else "pi"
    message = ("Pi Netbridge disabled; cellular routing kept" if not State.enabled
               else "Using Pi USB gateway")
    return {
        "ok": True,
        "app": "netbridge",
        "backend": "pi_netbridge",
        "build": "test",
        "updated_ms": now,
        "enabled": State.enabled,
        "usb_present": True,
        "usb_operstate": "up",
        "pi_reachable": True,
        "pi_route": State.enabled,
        "cellular_fallback": True,
        "pi_default_metric": 0,
        "dns_servers": ["10.55.0.1", "1.1.1.1", "8.8.8.8"],
        "dns_managed": State.enabled,
        "usb_storage_mounted": True,
        "usb_storage_source": "/dev/sda1",
        "usb_storage_mount": "/media/usb/1/SCOURGE",
        "usb_storage_fstype": "texfat",
        "service_mode": mode,
        "message": message,
    }


class Handler(BaseHTTPRequestHandler):
    status_file: Path | None = None

    def send_json(self, code: int, data: dict) -> None:
        body = (json.dumps(data) + "\n").encode()
        self.send_response(code)
        self.send_header("Content-Type", "application/json")
        self.send_header("Content-Length", str(len(body)))
        self.end_headers()
        self.wfile.write(body)

    def do_GET(self) -> None:  # noqa: N802
        if urlparse(self.path).path == "/status":
            data = status()
            if self.status_file is not None:
                self.status_file.write_text(json.dumps(data) + "\n")
            self.send_json(200, data)
        elif urlparse(self.path).path == "/health":
            self.send_json(200, {"ok": True, "service": "netbridge"})
        else:
            self.send_error(404)

    def do_POST(self) -> None:  # noqa: N802
        parsed = urlparse(self.path)
        if parsed.path != "/config":
            self.send_error(404)
            return
        if (self.headers.get("X-Netbridge-App") != "1"
                or self.headers.get("Origin") is not None):
            State.forbidden += 1
            self.send_json(403, {"ok": False, "reason": "forbidden"})
            return
        query = parse_qs(parsed.query)
        value = query.get("enabled", [None])[0]
        if value not in ("0", "1"):
            self.send_json(400, {"ok": False, "reason": "invalid_enabled"})
            return
        State.enabled = value == "1"
        State.mutations += 1
        data = status()
        if self.status_file is not None:
            self.status_file.write_text(json.dumps(data) + "\n")
        self.send_json(200, data)

    def log_message(self, fmt: str, *args: object) -> None:
        return


def main() -> int:
    parser = argparse.ArgumentParser()
    parser.add_argument("--ports-file", required=True)
    parser.add_argument("--status-file", required=True)
    args = parser.parse_args()
    ports_file = Path(args.ports_file)
    status_file = Path(args.status_file)
    Handler.status_file = status_file
    status_file.write_text(json.dumps(status()) + "\n")
    server = ThreadingHTTPServer(("127.0.0.1", 0), Handler)
    server.daemon_threads = True
    host, port = server.server_address
    ports_file.write_text(json.dumps({"http": port}) + "\n")
    try:
        server.serve_forever()
    except KeyboardInterrupt:
        pass
    finally:
        server.server_close()
    return 0


if __name__ == "__main__":
    sys.exit(main())
