# SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
# SPDX-License-Identifier: AGPL-3.0-only
"""Loopback-only manager stub for the SCOURGE Qt offscreen live-path test.

This is test data, not a manager implementation. It speaks the snake_case
shapes of packages/manager (PlanView, Job, LayoutDocument, AdoptResult) so the
QML HTTP boundaries are exercised without a car or a real package bundle.
"""
import json
import sys
from http.server import BaseHTTPRequestHandler, HTTPServer

STATE = {
    "job": None,
    "job_polls": 0,
    "last_job_body": None,
    "last_plan_body": None,
    "last_remove": None,
}

PACKAGES = [
    {"id": "battery", "version": "1.2.0", "display_name": "Battery",
     "provenance": "manager", "protected": False, "removable": True, "status": "ok"},
    {"id": "sigfree", "version": "1.4.0", "display_name": "Sigfree",
     "provenance": "image-baked", "protected": True, "removable": False, "status": "image-baked"},
    {"id": "wifi", "version": "0.9.0", "display_name": "WiFi",
     "provenance": "legacy-adopted", "protected": False, "removable": True, "status": "ok"},
]

LAYOUT = {
    "schema": 1, "revision": 7, "pages": 2, "cells_per_page": 12,
    "fallback_available": True,
    "tiles": [
        {"tile_id": "wifi", "package": "wifi", "order": 10, "page": 1, "cell": 4},
        {"tile_id": "sigfree", "package": "sigfree", "order": 20, "page": 2, "cell": 0},
    ],
    "all_apps": [],
}


def warning(wid, code, family, severity, h1, title, body, accept):
    # `code` is the stable acceptance key of a coded warning; the empty string
    # models a legacy warning that is accepted by its ID alone.
    return {"id": wid, "code": code, "family": family, "severity": severity, "h1": h1,
            "title": title, "body": body, "changes": [], "rollback": "Manager rollback.",
            "accept_required": accept}


def plan(bundle, allow_unsigned):
    wifi = bundle.rstrip("/").endswith("wifi")
    h1 = bundle.rstrip("/").endswith("h1")
    if h1:
        warnings = [warning("warn-h1-pairing", "", "irreversible", "hard", True,
                            "Resets existing pairing data",
                            "Pairing records cannot be restored.", True)]
        plan_id = "plan-h1-0123456789abcdef"
    elif wifi:
        warnings = [
            warning("warn-multi-step", "", "multi-step", "hard", False,
                    "Fixed multi-step migration", "Three ordered steps.", True),
            warning("warn-stop", "", "service-outage", "hard", False,
                    "Stops the WiFi daemon", "In-flight commands are not replayed.", True),
            warning("warn-move", "", "namespace-move", "hard", False,
                    "Moves /rw_data/wifi1b", "Journaled move with rollback.", True),
            warning("warn-account", "", "credential", "hard", False,
                    "Renames the account", "UID 0 preserved.", True),
            warning("warn-car", "", "car-evidence", "soft", False,
                    "No car validation", "Offline evidence only.", False),
            warning("warn-ports", "", "manifest", "soft", False,
                    "Ports are manifest-owned", "No hardcoded ports.", False),
        ]
        plan_id = "plan-wifi-0123456789abcdef"
    else:
        warnings = [
            warning("warn-write", "", "system-scope", "hard", False,
                    "Writes package files", "The transaction is journaled.", True),
            warning("warn-unit", "", "service", "hard", False,
                    "Starts a package service", "Prior state is captured.", True),
            warning("warn-note", "", "car-evidence", "soft", False,
                    "Car validation pending", "Offline evidence only.", False),
        ]
        plan_id = "plan-install-0123456789abcdef"
    trust = "signed:test-owner"
    if allow_unsigned:
        # The real manager turns an unsigned trust decision into its own H1
        # with the stable code `bundle.unsigned`; the UI must forward that code.
        trust = "unsigned"
        warnings.insert(0, warning("warn-unsigned-bundle", "bundle.unsigned", "unsigned-bundle",
                                   "hard", True, "Unsigned bundle",
                                   "No signature was verified for this bundle.", True))
    return {
        "id": bundle.rstrip("/").split("/")[-1] or "wifi",
        "version": "0.9.0", "display_name": "WiFi" if wifi or h1 else "Demo",
        "protected": False, "removable": True, "requires_reboot": h1,
        "provenance": "manager", "operations": [], "notes": ["Manager plan generated from the bundle."],
        "micom": [], "schema": 2, "lineage": "scourge.demo", "scope": "package",
        "replaces": [], "system_steps": ["Quiesce", "Apply", "Commit"],
        "warnings": warnings, "firmware": "test-firmware", "trust": trust,
        "registry_rev": 7, "live_state": "parked:P", "plan_id": plan_id,
        "plan_sha256": "a" * 64, "consent_fp": "b" * 64, "contributions": [],
        "files": [
            {"destination": "/app/share/scourge/packages/demo/file", "action": "write",
             "expected": "absent", "result": "c" * 64, "description": "package file"},
        ],
    }


def job_for(body):
    return {
        "id": "job-1", "bundle": body.get("bundle", ""), "approve": True,
        "allow_unsigned": body.get("allow_unsigned", False),
        "status": "pending", "created": 1, "updated": 1,
        "plan_id": body.get("plan_id", ""), "plan_sha256": body.get("plan_sha256", ""),
        "consent_fp": body.get("consent_fp", ""),
        "accept_warnings": body.get("accept_warnings", []),
        "accepted_warning_ids": body.get("accepted_warning_ids", []),
        "confirm_h1": body.get("confirm_h1", False),
        "trust_decision": "unsigned" if body.get("allow_unsigned") else "signed:test-owner",
        "completion_seq": 0, "started_at": None, "finished_at": None, "receipt_id": None,
        "changed": [], "unchanged": [], "rolled_back": [], "soft_warnings": [],
        "reboot_required": False,
        "phases": [
            {"name": "load", "status": "pending", "detail": "", "started_at": 0, "finished_at": 0},
            {"name": "consent", "status": "pending", "detail": "", "started_at": 0, "finished_at": 0},
            {"name": "apply", "status": "pending", "detail": "", "started_at": 0, "finished_at": 0},
            {"name": "finalize", "status": "pending", "detail": "", "started_at": 0, "finished_at": 0},
        ],
        "receipt": None, "error": None,
    }


class Handler(BaseHTTPRequestHandler):
    def log_message(self, *args):
        pass

    def send_json(self, code, value):
        body = json.dumps(value).encode()
        self.send_response(code)
        self.send_header("Content-Type", "application/json")
        self.send_header("Content-Length", str(len(body)))
        self.end_headers()
        self.wfile.write(body)

    def body(self):
        length = int(self.headers.get("Content-Length") or 0)
        if length == 0:
            return {}
        return json.loads(self.rfile.read(length))

    def do_GET(self):
        path = self.path.split("?", 1)[0]
        if path == "/health":
            self.send_json(200, {"ok": True, "version": "test-manager", "package_mode": "permissioned",
                                 "state_revision": "7", "recovery": None,
                                 "pending_transaction": None})
        elif path == "/packages":
            self.send_json(200, PACKAGES)
        elif path == "/status":
            query = self.path.split("?", 1)[1] if "?" in self.path else ""
            if "id=battery" in query:
                self.send_json(200, {
                    "id": "battery", "state_revision": "7",
                    "installed": {
                        "id": "battery", "version": "1.2.0", "display_name": "Battery",
                        "manifest_sha256": "b" * 64, "provenance": "manager",
                        "protected": False, "removable": True, "requires_reboot": False,
                        "installed_at": 1, "files": [], "operations": [], "services": [],
                        "data": [], "micom": [], "lineage": "scourge.battery",
                        "class": "app", "scope": "package", "provides": [],
                        "conflicts": [], "replaces": [], "ui_tiles": [],
                        "ui_contributions": [], "legacy_id": "", "adoption_backup": None,
                        "replaced_receipts": [], "legacy_service": None,
                        "legacy_service_active": False,
                    },
                    "verify": [],
                })
                return
            self.send_json(200, {
                "id": "wifi", "state_revision": "7",
                "installed": {
                    "id": "wifi", "version": "0.9.0", "display_name": "WiFi",
                    "manifest_sha256": "d" * 64, "provenance": "legacy-adopted",
                    "protected": False, "removable": True, "requires_reboot": False,
                    "installed_at": 1, "files": [], "operations": [], "services": ["wifi-daemon.service"],
                    "data": ["/rw_data/wifi"], "micom": [], "lineage": "scourge.wifi",
                    "class": "app", "scope": "system", "provides": [{"name": "wifi.radio", "version": 1}],
                    "conflicts": [], "replaces": [], "ui_tiles": [{"tile_id": "wifi", "order": 10,
                                                                   "display_name": "WiFi"}],
                    "ui_contributions": [], "legacy_id": "wifi1b", "adoption_backup": "/private/snapshot",
                    "replaced_receipts": [], "legacy_service": "wifi1b-daemon.service",
                    "legacy_service_active": False,
                },
                "verify": [
                    {"name": "wifi", "status": "ok", "detail": "managed files match"},
                    {"name": "wifi-daemon.service", "status": "ok", "detail": "declared"},
                ],
            })
        elif path == "/vehicle":
            self.send_json(200, {"gear": "P", "known": True, "age_ms": 0, "parked": True,
                                 "state_revision": "7"})
        elif path == "/config":
            self.send_json(200, {"package_mode": "permissioned", "root_shell": True,
                                 "log_max_bytes": 1048576, "log_total_max_bytes": 8388608,
                                 "audit_shell_commands": True, "state_revision": "7"})
        elif path == "/jobs":
            jobs = [STATE["job"]] if STATE["job"] else []
            self.send_json(200, {"jobs": jobs, "completion_seq": 1, "state_revision": "7"})
        elif path == "/jobs/job-1":
            if STATE["job"] is None:
                self.send_json(404, {"error": "no such job"})
                return
            STATE["job_polls"] += 1
            job = STATE["job"]
            if STATE["job_polls"] < 2:
                job["status"] = "running"
                job["phases"][0]["status"] = "ok"
                job["phases"][1]["status"] = "ok"
                job["phases"][2]["status"] = "running"
            else:
                job["status"] = "ok"
                job["completion_seq"] = 1
                job["receipt_id"] = "receipt-1"
                job["changed"] = ["/app/share/scourge/packages/demo/file"]
                job["unchanged"] = ["/app/share/scourge/packages/demo/other"]
                job["reboot_required"] = False
                for phase in job["phases"]:
                    phase["status"] = "ok"
                job["receipt"] = {"package": "WiFi", "version": "0.9.0"}
            self.send_json(200, job)
        elif path == "/layout/tiles":
            self.send_json(200, LAYOUT)
        elif path == "/ui/contributions":
            host = "tweaks" if "host=tweaks" in self.path else "network"
            count = 2 if host == "tweaks" else 1
            self.send_json(200, {"contract": "ui.contributions@1", "schema": 1, "host": host,
                                 "state_revision": "7", "descriptors": [{"id": f"{host}.{i}"}
                                                                        for i in range(count)]})
        elif path == "/receipts/last":
            self.send_json(200, {"receipt": {"package": "WiFi", "version": "0.9.0",
                                             "transaction": "receipt-1", "status": "ok"},
                                 "state_revision": "7"})
        elif path == "/logs":
            self.send_json(200, {"source": "scourged", "lines": [
                "plan wifi consent_fp=bbb", "job job-1 phase=apply"]})
        elif path == "/adopt":
            if "legacy_id=battery" in self.path:
                self.send_json(200, {"status": "verified", "legacy_id": "battery",
                                     "package": "battery", "inventory_path": "/rw_data/battery",
                                     "managed": ["/rw_data/battery/bin/battery_daemon",
                                                 "/rw_data/battery/BatteryTile.qml"],
                                     "owner_data": ["/rw_data/battery/config.json"],
                                     "service": "battery-daemon.service",
                                     "service_active": False, "service_stopped": False})
            else:
                self.send_json(400, {"error": "legacy id is not in the catalog"})
        elif path == "/test/last":
            self.send_json(200, {"job": STATE["last_job_body"], "plan": STATE["last_plan_body"]})
        elif path == "/test/remove":
            self.send_json(200, {"remove": STATE["last_remove"]})
        elif path == "/test/reset":
            STATE["job"] = None
            STATE["job_polls"] = 0
            STATE["last_job_body"] = None
            STATE["last_plan_body"] = None
            STATE["last_remove"] = None
            self.send_json(200, {"ok": True})
        else:
            self.send_json(404, {"error": "no such endpoint"})

    def do_POST(self):
        path = self.path.split("?", 1)[0]
        body = self.body()
        if path == "/plan":
            STATE["last_plan_body"] = body
            self.send_json(200, plan(body.get("bundle", ""),
                                     body.get("allow_unsigned") is True))
        elif path == "/jobs":
            STATE["last_job_body"] = body
            STATE["job"] = job_for(body)
            STATE["job_polls"] = 0
            self.send_json(202, {"job": STATE["job"], "state_revision": "7"})
        elif path == "/remove":
            if body.get("approve") is not True:
                if body.get("id") == "battery":
                    hard = [
                        ("warn-unsigned", "bundle.unsigned", True, "Unsigned removal",
                         "The receipt is unsigned."),
                        ("warn-inverse", "remove.migration-inverse", False,
                         "Runs the migration inverse", "Restores the prior files."),
                        ("warn-host", "remove.host-qml-restore", False,
                         "Restores host QML", "The recorded host variant is checked."),
                        ("warn-legacy", "remove.legacy-service-restore", False,
                         "Restores the legacy service", "Prior unit state is replayed."),
                        ("warn-receipt", "remove.receipt-restore", False,
                         "Restores the legacy receipt", "The snapshot receipt is restored."),
                        ("warn-marker", "remove.marker-remove", False,
                         "Removes the migration marker", "The marker is retired."),
                    ]
                    warnings = [
                        {"id": wid, "code": code, "h1": h1, "severity": "hard",
                         "accept_required": True, "title": title, "body": body_text}
                        for wid, code, h1, title, body_text in hard
                    ]
                    warnings.append({
                        "id": "warn-owner", "code": "remove.owner-data-preserve",
                        "severity": "soft", "accept_required": False,
                        "title": "Keeps owner data", "body": "Owner data is preserved.",
                    })
                    self.send_json(200, {
                        "status": "planned", "plan_id": "plan-battery-1",
                        "consent_fp": "fp-battery",
                        "accept_required": [code for _, code, _, _, _ in hard],
                        "accepted_warnings": [
                            {"code": code, "id": wid}
                            for wid, code, _, _, _ in hard
                        ] + [{"code": "remove.owner-data-preserve", "id": "warn-owner"}],
                        "warnings": warnings,
                    })
                else:
                    self.send_json(403, {"error": "explicit approval is required"})
            else:
                STATE["last_remove"] = body
                self.send_json(200, {"id": body.get("id", ""), "removed": True,
                                     "state_revision": "7"})
        elif path == "/adopt":
            self.send_json(200, {"status": "adopted", "legacy_id": body.get("legacy_id", ""),
                                 "package": "battery", "inventory_path": "/rw_data/battery",
                                 "managed": ["/rw_data/battery/bin/battery_daemon"],
                                 "owner_data": ["/rw_data/battery/config.json"],
                                 "snapshot": "/private/adoption-snapshot",
                                 "service": "battery-daemon.service",
                                 "service_active": False, "service_stopped": True})
        elif path == "/ui/seen":
            self.send_json(200, {"ok": True, "last_seen_seq": body.get("last_seen_seq", 0),
                                 "completion_seq": 1, "state_revision": "7"})
        elif path == "/layout/rebuild":
            LAYOUT["revision"] = 8
            self.send_json(200, LAYOUT)
        else:
            self.send_json(404, {"error": "no such endpoint"})


def main():
    port = int(sys.argv[1]) if len(sys.argv) > 1 else 18094
    server = HTTPServer(("127.0.0.1", port), Handler)
    print(f"stub manager on 127.0.0.1:{port}", flush=True)
    server.serve_forever()


if __name__ == "__main__":
    main()
