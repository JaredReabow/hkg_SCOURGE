#!/usr/bin/env python3
# SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
# SPDX-License-Identifier: AGPL-3.0-only
"""Loopback stub of the scourged `POST /service` route and receiver status.

The packaged AirPlay page is driven against this server by the offline Qt 6
gate. It holds the smallest contract the page depends on and nothing else:

- `/service` refuses a body without `approve: true`, exactly like the manager;
- `/service403` always refuses, for the control-unavailable path;
- `/status?state=...` returns a receiver answer: `off`, `on`, `streaming`,
  `starting`, `stopping`, `unknown`, `bogus` or `missing` (an empty object);
  `ok=0` adds an explicit `"ok": false` to the answer, a negative reply whose
  state string the page must still reject;
- `/__requests` returns the recorded POSTs so the test can assert the body.

Standard library only, bound to 127.0.0.1, no dependency and no car claim.
"""
from __future__ import annotations

import argparse
import json
import threading
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from urllib.parse import parse_qs, urlsplit

LOCK = threading.Lock()
REQUESTS: list[dict[str, str]] = []


class Handler(BaseHTTPRequestHandler):
    protocol_version = "HTTP/1.1"

    def log_message(self, fmt, *args):  # keep the gate output readable
        pass

    def send_json(self, code: int, payload) -> None:
        body = json.dumps(payload).encode("utf-8")
        self.send_response(code)
        self.send_header("Content-Type", "application/json")
        self.send_header("Content-Length", str(len(body)))
        self.end_headers()
        self.wfile.write(body)

    def do_GET(self) -> None:
        parts = urlsplit(self.path)
        if parts.path == "/status":
            query = parse_qs(parts.query)
            state = query.get("state", ["off"])[0]
            # ok=0 makes the stub answer an explicit negative, like a
            # manager-mediated status route that refuses while a state string
            # rides along; the page must fail closed on it.
            ok = query.get("ok", ["1"])[0].lower() not in ("0", "false", "no")
            if state == "missing":
                self.send_json(200, {})
            elif state in ("unknown", "bogus"):
                self.send_json(200, {"state": state})
            else:
                payload = {
                    "state": state,
                    "video_active": state == "streaming",
                    "audio_active": state == "streaming",
                    "video_frames": 12 if state == "streaming" else 0,
                    "audio_frames": 48 if state == "streaming" else 0,
                    "mdns": {"state": "advertising"},
                    "park": {"park": True, "park_known": True,
                             "policy": "park_only"},
                }
                if not ok:
                    payload["ok"] = False
                self.send_json(200, payload)
            return
        if parts.path == "/__requests":
            with LOCK:
                self.send_json(200, list(REQUESTS))
            return
        self.send_json(404, {"error": "not_found"})

    def do_POST(self) -> None:
        length = int(self.headers.get("Content-Length") or 0)
        raw = self.rfile.read(length).decode("utf-8", "replace")
        with LOCK:
            REQUESTS.append({"path": self.path, "body": raw})
        parts = urlsplit(self.path)
        if parts.path == "/service403":
            self.send_json(403, {"error": "runtime_control_denied"})
            return
        if parts.path != "/service":
            self.send_json(404, {"error": "not_found"})
            return
        try:
            body = json.loads(raw)
        except ValueError:
            self.send_json(400, {"error": "bad_request"})
            return
        if not isinstance(body, dict) or body.get("approve") is not True:
            self.send_json(403, {"error": "approval_required"})
            return
        action = body.get("action")
        if action not in ("start", "stop"):
            self.send_json(400, {"error": "bad_request"})
            return
        self.send_json(200, {"ok": True, "id": body.get("id"),
                             "action": action})


def main() -> int:
    parser = argparse.ArgumentParser()
    parser.add_argument("--port-file", required=True)
    args = parser.parse_args()
    server = ThreadingHTTPServer(("127.0.0.1", 0), Handler)
    server.daemon_threads = True
    with open(args.port_file, "w", encoding="utf-8") as handle:
        handle.write(f"{server.server_address[1]}\n")
    try:
        server.serve_forever()
    except KeyboardInterrupt:
        pass
    finally:
        server.server_close()
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
