#!/usr/bin/env python3
# SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
# SPDX-License-Identifier: AGPL-3.0-only
"""A stand-in for the manager control route, for tweaks-core bridge tests.

Speaks the same JSON-over-HTTP-on-a-Unix-socket protocol as
``scourged``'s ``/v1/control`` and ``/v1/control/redeem`` so the bridge can be
tested without a real manager, registry or receipt. Every request is appended
to the log file as one JSON line, so a test can assert what the bridge
forwarded and that it never asked for anything else.

Options exist only to provoke the bridge's own refusals (stale/future
``core_rev``, a replayed nonce, an expired capability, a manager refusal).
"""

import argparse
import json
import os
import socket
import sys
import time


def read_request(conn):
    data = b""
    while b"\r\n\r\n" not in data:
        chunk = conn.recv(4096)
        if not chunk:
            return None
        data += chunk
    head, _, body = data.partition(b"\r\n\r\n")
    lines = head.decode("latin-1").split("\r\n")
    method, path, _ = lines[0].split(" ", 2)
    headers = {}
    for line in lines[1:]:
        if ":" in line:
            name, value = line.split(":", 1)
            headers[name.strip().lower()] = value.strip()
    want = int(headers.get("content-length", "0"))
    while len(body) < want:
        chunk = conn.recv(4096)
        if not chunk:
            break
        body += chunk
    return method, path, body[:want].decode("utf-8", "replace")


def respond(conn, status, payload):
    body = json.dumps(payload).encode()
    reason = {200: "OK", 403: "Forbidden", 409: "Conflict", 404: "Not Found"}.get(
        status, "Error"
    )
    conn.sendall(
        (
            f"HTTP/1.1 {status} {reason}\r\nContent-Type: application/json\r\n"
            f"Content-Length: {len(body)}\r\nConnection: close\r\n\r\n"
        ).encode()
        + body
    )


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("socket_path")
    parser.add_argument("log_path")
    parser.add_argument("--ttl", type=int, default=30)
    parser.add_argument("--nonce", default="")
    parser.add_argument("--core-rev-delta", type=int, default=0)
    parser.add_argument("--refuse", default="")
    parser.add_argument("--refuse-status", type=int, default=409)
    parser.add_argument("--requests", type=int, default=64)
    args = parser.parse_args()

    if os.path.exists(args.socket_path):
        os.unlink(args.socket_path)
    server = socket.socket(socket.AF_UNIX, socket.SOCK_STREAM)
    server.bind(args.socket_path)
    server.listen(8)
    with open(args.log_path, "a", buffering=1) as log:
        for _ in range(args.requests):
            conn, _ = server.accept()
            try:
                request = read_request(conn)
                if request is None:
                    continue
                method, path, body = request
                try:
                    parsed = json.loads(body) if body else {}
                except json.JSONDecodeError:
                    parsed = {"raw": body}
                log.write(json.dumps({"method": method, "path": path, "body": parsed}) + "\n")

                if args.refuse and path != "/v1/control/redeem":
                    respond(
                        conn,
                        args.refuse_status,
                        {
                            "ok": False,
                            "error": args.refuse,
                            "message": "the manager refused this apply",
                        },
                    )
                    continue

                if path == "/v1/control" and method == "POST":
                    nonce = args.nonce or f"testnonce{int(time.time() * 1000) % 10**8:08d}"
                    core_rev = int(parsed.get("core_rev", 0)) + args.core_rev_delta
                    capability = {
                        "version": 1,
                        "host": parsed.get("host", ""),
                        "id": parsed.get("id", ""),
                        "owner_package": "a",
                        "owner_manifest_sha256": "manifest-a",
                        "registry_generation": str(parsed.get("state_revision", "")),
                        "core_rev": core_rev,
                        "nonce": nonce,
                        "expiry": int(time.time()) + args.ttl,
                        "intent_sha256": "0" * 64,
                        "intent_kind": "run" if parsed.get("run") else "value",
                    }
                    respond(
                        conn,
                        200,
                        {
                            "ok": True,
                            "capability": capability,
                            "state_revision": str(parsed.get("state_revision", "")),
                            "core_rev": core_rev,
                            "expires_at": capability["expiry"],
                        },
                    )
                elif path == "/v1/control/redeem" and method == "POST":
                    capability = parsed.get("capability", {})
                    respond(
                        conn,
                        200,
                        {
                            "ok": True,
                            "redemption": {
                                "host": capability.get("host", ""),
                                "id": capability.get("id", ""),
                                "owner_package": capability.get("owner_package", ""),
                                "registry_generation": capability.get(
                                    "registry_generation", ""
                                ),
                                "core_rev": capability.get("core_rev", 0),
                                "intent_kind": capability.get("intent_kind", "value"),
                                "redeemed_at": int(time.time()),
                            },
                            "state_revision": capability.get("registry_generation", ""),
                            "core_rev": parsed.get("core_rev", 0),
                        },
                    )
                else:
                    respond(conn, 404, {"ok": False, "error": "no-such-endpoint"})
            finally:
                conn.close()
    server.close()
    return 0


if __name__ == "__main__":
    sys.exit(main())
