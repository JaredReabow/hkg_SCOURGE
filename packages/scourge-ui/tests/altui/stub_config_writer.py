#!/usr/bin/env python3
# SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
# SPDX-License-Identifier: AGPL-3.0-only
"""Tiny HTTP fixture for the AltUI config reader/writer QML gate."""
import argparse
import http.server
import json
import pathlib
import sys
import threading
import urllib.parse

VALID = {"schema": 1, "hidden": ["phone"], "order": [["ev", "map"], []]}
SEQUENCE = [
    {"schema": 1, "hidden": ["phone"]},
    {"schema": 1, "hidden": ["phone", "manual"]},
]
# Held GET response for the stale-read race test: /slow.json blocks until
# /release-slow arrives, so a test can keep a GET in flight across a save and
# then deliver the pre-save response.
SLOW = {"schema": 1, "hidden": ["phone"], "order": [["map"], []]}
STATE = {"gets": 0, "last_post": None}
SLOW_STARTED = threading.Event()
SLOW_RELEASE = threading.Event()


class Handler(http.server.BaseHTTPRequestHandler):
    store = None

    def log_message(self, *args):
        pass

    def send_json(self, status, value):
        body = json.dumps(value).encode()
        self.send_response(status)
        self.send_header("Content-Type", "application/json")
        self.send_header("Content-Length", str(len(body)))
        self.end_headers()
        self.wfile.write(body)

    def do_GET(self):
        path = urllib.parse.urlsplit(self.path).path
        if path == "/valid.json":
            body = json.dumps(VALID).encode()
        elif path == "/invalid.json":
            body = b"{bad"
        elif path == "/empty.json":
            body = b""
        elif path == "/sequence.json":
            idx = min(STATE["gets"], len(SEQUENCE) - 1)
            STATE["gets"] += 1
            body = json.dumps(SEQUENCE[idx]).encode()
        elif path == "/slow.json":
            SLOW_STARTED.set()
            SLOW_RELEASE.wait(timeout=15)
            body = json.dumps(SLOW).encode()
        elif path == "/release-slow":
            SLOW_STARTED.wait(timeout=5)
            SLOW_RELEASE.set()
            self.send_json(200, {"ok": True})
            return
        else:
            self.send_json(404, {"ok": False})
            return
        self.send_response(200)
        self.send_header("Content-Type", "application/json")
        self.send_header("Content-Length", str(len(body)))
        self.end_headers()
        try:
            self.wfile.write(body)
        except (BrokenPipeError, ConnectionResetError):
            pass

    def do_POST(self):
        length = int(self.headers.get("Content-Length", "0"))
        body = self.rfile.read(length)
        path = urllib.parse.urlsplit(self.path).path
        if path == "/ui/altui":
            STATE["last_post"] = body
            if self.store:
                pathlib.Path(self.store).write_bytes(body)
            self.send_json(200, {"ok": True, "bytes": len(body)})
        elif path == "/ui/altui-race":
            # Race-test writer: accepts the save without touching the store
            # file the main gate asserts on.
            STATE["last_post"] = body
            self.send_json(200, {"ok": True, "bytes": len(body)})
        else:
            self.send_json(503, {"ok": False, "error": "writer unavailable"})


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--port-file", required=True)
    parser.add_argument("--store", required=True)
    args = parser.parse_args()
    Handler.store = args.store
    server = http.server.ThreadingHTTPServer(("127.0.0.1", 0), Handler)
    port = server.server_address[1]
    pathlib.Path(args.port_file).write_text(str(port))
    thread = threading.Thread(target=server.serve_forever, daemon=True)
    thread.start()
    try:
        thread.join()
    except KeyboardInterrupt:
        pass
    return 0


if __name__ == "__main__":
    sys.exit(main())
