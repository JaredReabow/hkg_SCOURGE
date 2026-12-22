// SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
// SPDX-License-Identifier: AGPL-3.0-only
// PREVIEW DATA ONLY. The docs/25 manager API (schema 2, jobs, layout,
// adoption, trust) is not implemented yet. This file keeps the overlay
// usable against the current overlay host and is always paired with the
// visible "Manager API: preview data" marker in the rail. It is never
// treated as installed state by the manager.
import QtQuick 2.0
import "prefs"

QtObject {
    id: demo

    function packages() {
        return [
            {
                id: "battery", name: "Battery", version: "1.2.0",
                state: "installed", trust: "signed", kind: "app", scope: "package",
                size: "4.2 MB", lineage: "scourge.battery", protected: false,
                adopted: false, legacy: false, deprecated: false,
                source: "USB bundle · owner key 7F3A:9C21",
                validation: [
                    { label: "Manager plan/apply", status: "pass", detail: "offline + VM" },
                    { label: "QML offscreen", status: "pass", detail: "1920 + 1280" },
                    { label: "Car", status: "warn", detail: "not validated" }
                ],
                tiles: [{ id: "battery", page: 1, slot: 4, state: "placed" }],
                services: [{ unit: "battery-daemon.service", state: "active", policy: "enable · start require" }],
                capabilities: [{ name: "battery.preheat", version: 1, direction: "provides" }],
                relations: [{ kind: "requires", target: "battery-core@1" }],
                rollback: "Restores the previous battery daemon, unit state and receipt.",
                danger: "Remove opens a plan; data under /rw_data/battery is owner data."
            },
            {
                id: "wifi", name: "WiFi", version: "0.9.0",
                state: "installed", trust: "owner-key", kind: "app", scope: "system",
                size: "6.8 MB", lineage: "scourge.wifi", protected: false,
                adopted: true, legacy: false, deprecated: false,
                source: "USB bundle · owner key 7F3A:9C21",
                validation: [
                    { label: "Manager plan/apply", status: "pass", detail: "offline-only fixtures" },
                    { label: "QML offscreen", status: "pass", detail: "1920 + 1280" },
                    { label: "Car", status: "warn", detail: "not validated" }
                ],
                tiles: [{ id: "wifi", page: 1, slot: 2, state: "placed" }],
                services: [{ unit: "wifi-daemon.service", state: "active", policy: "enable · start require" }],
                capabilities: [
                    { name: "wifi.radio", version: 1, direction: "provides" },
                    { name: "ui.host.network", version: 1, direction: "requires", range: ">=1" }
                ],
                relations: [
                    { kind: "replaces", target: "wifi1b" },
                    { kind: "conflicts", target: "scourge.legacy.wifi", severity: "exclusive" }
                ],
                rollback: "Restores the Wifi1b files, data, account and unit state. Old WiFi has no restore path.",
                danger: "Removing WiFi returns the package to unmanaged Wifi1b state; owner data remains."
            },
            {
                id: "tweaks", name: "Tweaks", version: "2.0.0",
                state: "installed", trust: "signed", kind: "app", scope: "package",
                size: "3.9 MB", lineage: "scourge.tweaks", protected: false,
                adopted: false, legacy: false, deprecated: false,
                source: "USB bundle · owner key 7F3A:9C21",
                validation: [
                    { label: "Manager plan/apply", status: "pass", detail: "offline + VM" },
                    { label: "QML offscreen", status: "pass", detail: "1920 + 1280" },
                    { label: "Car", status: "warn", detail: "not validated" }
                ],
                tiles: [{ id: "tweaks", page: 3, slot: 2, state: "placed" }],
                services: [{ unit: "tweaks.service", state: "active", policy: "enable · start try" }],
                capabilities: [{ name: "ui.host.tweaks", version: 1, direction: "provides" }],
                relations: [{ kind: "requires", target: "tweaks.core@1" }],
                rollback: "Restores the host and preserves /rw_data/tweaks.",
                danger: "Removing the host is blocked while tweak modules are installed."
            },
            {
                id: "tweaks-core", name: "Tweaks Core", version: "1.0.0",
                state: "installed", trust: "signed", kind: "runtime", scope: "system",
                size: "8.1 MB", lineage: "scourge.tweaks-core", protected: false,
                adopted: false, legacy: false, deprecated: false,
                source: "USB bundle · owner key 7F3A:9C21",
                validation: [
                    { label: "Manager plan/apply", status: "pass", detail: "offline + VM" },
                    { label: "Car", status: "warn", detail: "not validated" }
                ],
                tiles: [],
                services: [{ unit: "tweaks-core.service", state: "active", policy: "enable · start require" }],
                capabilities: [{ name: "tweaks.core", version: 1, direction: "provides" }],
                relations: [],
                rollback: "Restores the previous backend binary and unit state.",
                danger: "Removal is blocked while tweak modules require the core."
            },
            {
                id: "reboot", name: "Reboot", version: "1.0.0",
                state: "installed", trust: "signed", kind: "app", scope: "package",
                size: "1.2 MB", lineage: "scourge.reboot", protected: false,
                adopted: false, legacy: false, deprecated: false,
                source: "USB bundle · owner key 7F3A:9C21",
                validation: [
                    { label: "QML offscreen", status: "pass", detail: "1920 + 1280" },
                    { label: "Car", status: "warn", detail: "driving exception not validated" }
                ],
                tiles: [{ id: "reboot", page: 3, slot: 3, state: "placed" }],
                services: [{ unit: "reboot.service", state: "active", policy: "enable · start try" }],
                capabilities: [{ name: "reboot.action", version: 1, direction: "provides" }],
                relations: [],
                rollback: "No rollback; reboot is an action, not a mutation.",
                danger: "Deliberately usable while driving; the owner approves that exception."
            },
            {
                id: "java", name: "Java Runtime", version: "17.0.2",
                state: "installed", trust: "signed", kind: "runtime", scope: "package",
                size: "48 MB", lineage: "scourge.java", protected: false,
                adopted: false, legacy: false, deprecated: false,
                source: "USB bundle · owner key 7F3A:9C21",
                validation: [
                    { label: "Manager plan/apply", status: "pass", detail: "offline" },
                    { label: "Car", status: "warn", detail: "not validated" }
                ],
                tiles: [],
                services: [],
                capabilities: [{ name: "runtime.java", version: 17, direction: "provides" }],
                relations: [],
                rollback: "Restores the previous runtime directory.",
                danger: "Headless utility; no tile and no service."
            },
            {
                id: "sigfree", name: "Sigfree", version: "1.4.0",
                state: "installed", trust: "image-baked", kind: "mod", scope: "system",
                size: "12 KB", lineage: "scourge.sigfree", protected: true,
                adopted: false, legacy: false, deprecated: false,
                source: "image-baked reference patch",
                validation: [
                    { label: "Eleven update stubs", status: "pass", detail: "car-validated (build 5)" },
                    { label: "DeSMACK post-boot", status: "warn", detail: "unmeasured" },
                    { label: "Apply/repair path", status: "warn", detail: "WIP" }
                ],
                tiles: [{ id: "sigfree", page: 2, slot: 0, state: "placed" }],
                services: [],
                capabilities: [{ name: "sigfree.unsigned", version: 1, direction: "provides" }],
                relations: [],
                rollback: "Restores the known-good stub set; DeSMACK state is reported, never guessed.",
                danger: "Protected platform package; no uninstall."
            },
            {
                id: "scourge-ui", name: "SCOURGE UI", version: "0.8.0",
                state: "installed", trust: "signed", kind: "platform", scope: "system",
                size: "1.1 MB", lineage: "scourge.ui", protected: true,
                adopted: false, legacy: false, deprecated: false,
                source: "platform package",
                validation: [
                    { label: "Qt offscreen", status: "pass", detail: "1920 + 1280" },
                    { label: "Car", status: "warn", detail: "adapter lane WIP" }
                ],
                tiles: [{ id: "scourge", page: 1, slot: 5, state: "placed" }],
                services: [],
                capabilities: [{ name: "ui.scourge", version: 1, direction: "provides" }],
                relations: [],
                rollback: "Platform-owned; the adapter and this UI ship together.",
                danger: "Protected platform package; no uninstall."
            },
            {
                id: "wifi1b", name: "Wifi1b", version: "0.7.2",
                state: "legacy", trust: "unverified", kind: "app", scope: "system",
                size: "5.4 MB", lineage: "scourge.legacy.wifi1b", protected: false,
                adopted: false, legacy: true, deprecated: false,
                source: "legacy USB installer · no receipt",
                validation: [
                    { label: "Inventory", status: "pass", detail: "5 managed · 4 match · 1 modified" },
                    { label: "Car", status: "warn", detail: "pre-migration state" }
                ],
                tiles: [{ id: "wifi1b", page: 2, slot: 6, state: "placed" }],
                services: [{ unit: "wifi1b-daemon.service", state: "active", policy: "legacy installer" }],
                capabilities: [{ name: "wifi.radio", version: 1, direction: "provides" }],
                relations: [{ kind: "replaced_by", target: "wifi" }],
                rollback: "Adoption snapshots the exact inventory before any receipt is written.",
                danger: "Legacy install is unmanaged. Adopt verifies every managed file; it is not install."
            },
            {
                id: "wifi-old", name: "WiFi (deprecated)", version: "1.2.0",
                state: "deprecated", trust: "unverified", kind: "app", scope: "system",
                size: "4.8 MB", lineage: "scourge.legacy.wifi", protected: false,
                adopted: false, legacy: false, deprecated: true,
                source: "legacy USB installer · superseded",
                validation: [
                    { label: "Status", status: "warn", detail: "deprecated, never adoptable" }
                ],
                tiles: [],
                services: [{ unit: "wifi-daemon.service", state: "active", policy: "legacy installer" }],
                capabilities: [{ name: "wifi.radio", version: 1, direction: "provides" }],
                relations: [{ kind: "replaced_by", target: "wifi" }],
                rollback: "No restore path. STOP and preserve state: packages/migrate is quarantined (docs/38 §3.1).",
                danger: "Deprecated old WiFi is not adoptable and blocks the wifi rename; STOP and preserve state (docs/38 §3.1)."
            }
        ]
    }

    function counts() {
        return { all: 10, installed: 8, legacy: 1, deprecated: 1 }
    }

    function plans() {
        return {
            wifi: {
                id: "wifi", displayName: "WiFi", version: "0.9.0",
                summary: "Migrate Wifi1b to the maintained wifi package.",
                summaryLabel: "WiFi migration — 3 steps",
                planId: "plan-20261209-041",
                planSha256: "9f2a4c1e7b0d…c41e",
                registryRev: 42,
                age: "2 min",
                stale: false,
                trust: "Owner key 7F3A:9C21 · Ed25519",
                signed: true, unsigned: false,
                preflight: {
                    freeBytes: "3.1 GB", freeInodes: "184k", reserve: "512 MB",
                    fit: true, detail: "adoption snapshot + rollback + reserve included"
                },
                changes: [
                    { kind: "stop", path: "wifi1b-daemon.service", detail: "quiesce · capture prior state" },
                    { kind: "move", path: "/rw_data/wifi1b → /rw_data/wifi", detail: "atomic same-filesystem move" },
                    { kind: "rename", path: "account wifi1b → wifi", detail: "UID 0 preserved" },
                    { kind: "rename", path: "wifi1b-daemon.service → wifi-daemon.service", detail: "package-owned unit" },
                    { kind: "install", path: "scourge-packages/wifi/Page.qml + Tile.qml", detail: "adapter paths" },
                    { kind: "receipt", path: "wifi receipt", detail: "replaces wifi1b · legacy-adopted" }
                ],
                hardWarnings: [
                    { id: "w-replace-wifi1b", h1: false, title: "Replaces the installed Wifi1b receipt",
                      body: "Rollback returns to Wifi1b; old WiFi is not restored.",
                      rollback: "Re-adopts Wifi1b and restores its files, account and unit." },
                    { id: "w-stop-daemon", h1: false, title: "Stops the running WiFi daemon",
                      body: "In-flight commands are not repeated; radios are verified off.",
                      rollback: "Restarts Wifi1b in its prior state." },
                    { id: "w-move-data", h1: false, title: "Moves /rw_data/wifi1b to /rw_data/wifi",
                      body: "Journaled, same-filesystem move with a rollback snapshot.",
                      rollback: "Moves the data back." },
                    { id: "w-rename-account", h1: false, title: "Renames the wifi1b account to wifi",
                      body: "UID 0 preserved; SSH becomes wifi@… on the manifest-declared port.",
                      rollback: "Renames the account back." }
                ],
                softWarnings: [
                    { id: "s-car-evidence", title: "No car validation for this migration",
                      body: "Offline and VM evidence only." },
                    { id: "s-ports", title: "Ports are manifest-owned",
                      body: "The UI never hardcodes the new WiFi port." }
                ],
                multiStep: true,
                steps: ["STOP if old WiFi present", "Adopt Wifi1b", "Rename to wifi"]
            },
            sigfree: {
                id: "sigfree", displayName: "Sigfree", version: "1.4.0",
                summary: "Restore the known-good eleven-stub set and set the SMACK flag.",
                summaryLabel: "Sigfree repair",
                planId: "plan-20261209-042",
                planSha256: "6d1b90a2e3f4…8a07",
                registryRev: 42,
                age: "4 min",
                stale: false,
                trust: "Image-baked reference · known-good hash table",
                signed: true, unsigned: false,
                preflight: {
                    freeBytes: "3.1 GB", freeInodes: "184k", reserve: "512 MB",
                    fit: true, detail: "fits with reserve"
                },
                changes: [
                    { kind: "replace", path: "eleven vendor update stubs", detail: "known-good hash table" },
                    { kind: "flag", path: "SMACK enforcement flag", detail: "post-boot effect unmeasured" }
                ],
                hardWarnings: [
                    { id: "w-unsigned-stubs", h1: false, title: "Applies eleven unsigned update stubs",
                      body: "The normal-USB update path bypasses vendor signature checks.",
                      rollback: "Restores the previous stub set." },
                    { id: "w-desmack", h1: false, title: "Changes the SMACK enforcement flag",
                      body: "The post-boot effect is unmeasured; the change persists.",
                      rollback: "Restores the previous flag." }
                ],
                softWarnings: [
                    { id: "s-desmack-unmeasured", title: "DeSMACK post-boot effect is unmeasured",
                      body: "Recorded in the receipt; no accept control." }
                ],
                multiStep: false,
                steps: ["Apply stubs", "Set flag", "Commit receipt"]
            },
            install: {
                id: "airplay", displayName: "AirPlay", version: "0.1.0",
                summary: "Install AirPlay from the selected USB bundle.",
                summaryLabel: "Install AirPlay 0.1.0",
                planId: "plan-20261209-043",
                planSha256: "2c7e51b9d4a0…f102",
                registryRev: 42,
                age: "just now",
                stale: false,
                trust: "Owner key 7F3A:9C21 · Ed25519",
                signed: true, unsigned: false,
                preflight: {
                    freeBytes: "3.1 GB", freeInodes: "184k", reserve: "512 MB",
                    fit: true, detail: "fits with reserve"
                },
                changes: [
                    { kind: "install", path: "airplay receiver + helpers", detail: "package scope" },
                    { kind: "tile", path: "scourge-packages/airplay/Tile.qml", detail: "first free cell" }
                ],
                hardWarnings: [
                    { id: "w-ui-code", h1: false, title: "Adds package UI code",
                      body: "Only signed or owner-approved bundles may contribute UI.",
                      rollback: "Removes the tile and page." }
                ],
                softWarnings: [
                    { id: "s-car-airplay", title: "Car validation pending",
                      body: "Receiver and helper paths are not car-validated." }
                ],
                multiStep: false,
                steps: ["Verify bundle", "Install files", "Commit receipt"]
            },
            h1: {
                id: "airplay", displayName: "AirPlay", version: "0.1.0",
                summary: "Reinstall AirPlay and reset pairing data.",
                summaryLabel: "AirPlay pairing reset",
                planId: "plan-20261209-044",
                planSha256: "b81d02c6e5f7…31aa",
                registryRev: 42,
                age: "just now",
                stale: false,
                trust: "Owner key 7F3A:9C21 · Ed25519",
                signed: true, unsigned: false,
                preflight: {
                    freeBytes: "3.1 GB", freeInodes: "184k", reserve: "512 MB",
                    fit: true, detail: "fits with reserve"
                },
                changes: [
                    { kind: "remove", path: "airplay pairing records", detail: "irreversible" }
                ],
                hardWarnings: [
                    { id: "w-h1-pairing", h1: true, title: "Resets existing AirPlay pairing data",
                      body: "Pairing records cannot be restored. This needs owner confirmation.",
                      rollback: "Pairing data cannot be restored." }
                ],
                softWarnings: [],
                multiStep: false,
                steps: ["Verify bundle", "Reset pairing", "Reinstall"]
            }
        }
    }

    function job() {
        return {
            id: "job-20261209-04",
            packageName: "WiFi", version: "0.9.0",
            planId: "plan-20261209-041",
            receiptId: "rcpt-20261209-04",
            completionSeq: 7,
            phases: [
                { label: "Quiesce Wifi1b", state: "done" },
                { label: "Snapshot managed files", state: "done" },
                { label: "Move data and rename account", state: "done" },
                { label: "Install adapter QML", state: "done" },
                { label: "Commit receipt", state: "done" }
            ],
            changed: [
                "/rw_data/wifi (moved from wifi1b)",
                "account wifi (renamed from wifi1b)",
                "wifi-daemon.service",
                "scourge-packages/wifi/Tile.qml",
                "scourge-packages/wifi/Page.qml",
                "registry generation 42"
            ],
            unchanged: [
                "battery-daemon.service",
                "tweaks.service",
                "/rw_data/tweaks"
            ],
            rolledBack: [],
            softWarnings: [
                { id: "s-car-evidence", title: "No car validation for this migration",
                  body: "Offline and VM evidence only." }
            ],
            error: "",
            rebootRequired: true
        }
    }

    function adoption() {
        return {
            packageName: "Battery", legacyId: "battery",
            managedCount: 5, matchCount: 4, modifiedCount: 1,
            ownerDataCount: 2,
            blocked: true,
            stopReason: "1 modified managed file",
            currentStep: 1,
            steps: ["Detect", "Verify", "Snapshot", "Adopt"],
            summary: "MANAGED 5 · 4 match · 1 modified",
            ownerSummary: "OWNER DATA 2 · listed only, never hash-gated",
            inventory: [
                { component: "BatteryTile.qml", expected: "a1b2c3…", found: "a1b2c3…", verdict: "match", origin: "managed" },
                { component: "BatteryPage.qml", expected: "d4e5f6…", found: "d4e5f6…", verdict: "match", origin: "managed" },
                { component: "battery_daemon", expected: "778899…", found: "778899…", verdict: "match", origin: "managed" },
                { component: "battery-daemon.service", expected: "0a1b2c…", found: "0a1b2c…", verdict: "match", origin: "managed" },
                { component: "/rw_data/battery/config.json", expected: "3d4e5f…", found: "modified", verdict: "modified", origin: "managed" },
                { component: "/rw_data/battery/history.db", expected: "owner data", found: "present", verdict: "owner", origin: "owner" }
            ],
            notice: "Adopt writes a receipt only. It does not install, start services or request MICOM grants."
        }
    }

    function migration() {
        return {
            oldName: "WiFi (deprecated)", oldVersion: "1.2.0",
            intermediateName: "Wifi1b", intermediateVersion: "0.7.2",
            finalName: "WiFi", finalVersion: "0.9.0",
            rollbackTarget: "Wifi1b",
            oldOneWay: true,
            steps: [
                { title: "If old WiFi present: STOP and preserve state",
                  detail: "Historical packages/migrate is quarantined (docs/38 §3.1); do not build or run it. Preserve state; no supported removal path.",
                  tone: "danger" },
                { title: "Adopt Wifi1b exactly",
                  detail: "Verify the managed inventory, quiesce the daemon, snapshot, write legacy-adopted receipt.",
                  tone: "warning" },
                { title: "Rename to wifi",
                  detail: "Stop Wifi1b, move data, rename account and unit, install adapter QML, rebuild the registry.",
                  tone: "accent" }
            ]
        }
    }

    function layout() {
        return {
            // Gen5W eco3.0 has two Home pages, 12 cells each (6 × 2).
            pages: [
                { page: 1, free: [0, 1, 3, 6, 7, 8, 9, 10, 11], total: 12 },
                { page: 2, free: [1, 4, 5, 6, 7, 8, 9, 10, 11], total: 12 }
            ],
            cellsPerPage: 12,
            registry: [
                { page: 1, cell: 2, packageName: "WiFi", state: "placed", reason: "first free cell" },
                { page: 1, cell: 4, packageName: "Battery", state: "placed", reason: "first free cell" },
                { page: 1, cell: 5, packageName: "SCOURGE", state: "placed", reason: "first free cell" },
                { page: 2, cell: 0, packageName: "Sigfree", state: "placed", reason: "first free cell" },
                { page: 2, cell: 2, packageName: "Tweaks", state: "placed", reason: "first free cell" },
                { page: 2, cell: 3, packageName: "Reboot", state: "placed", reason: "first free cell" },
                { page: 0, cell: 0, packageName: "AirPlay", state: "fallback", reason: "no free cell · All Apps list" }
            ],
            fallback: ["AirPlay — All Apps only (no free cell)"],
            allMenusHost: true,
            basicHomeSupported: false,
            oemFixed: true,
            revision: 42,
            rebuilt: "12:01",
            rebuildEnabled: true
        }
    }

    function diagnostics() {
        return {
            health: [
                { name: "Manager daemon", status: "ok", detail: "up 2h 14m", checked: "12:04" },
                { name: "Storage", status: "warn", detail: "3.1 GB free", checked: "12:04" },
                { name: "Registry", status: "ok", detail: "rev 42 · 2 pages · 12 cells", checked: "12:03" },
                { name: "Terminal backend", status: "ok", detail: "parked-gated · local", checked: "12:04" }
            ],
            sources: ["scourged", "scourge-term", "scourge-micomd", "scourge-logd"],
            levels: ["all", "info", "warn", "error"],
            logs: [
                { time: "12:03:58", source: "scourged", level: "info", text: "plan wifi consent_fp=9f2a… registry_rev=42" },
                { time: "12:03:59", source: "scourged", level: "warn", text: "preflight reserve 512 MB; free 3.1 GB" },
                { time: "12:04:01", source: "scourge-term", level: "info", text: "session opened requested=parked" },
                { time: "12:04:02", source: "scourge-term", level: "info", text: "session closed reason=leave-page" },
                { time: "12:04:05", source: "scourge-micomd", level: "error", text: "grant denied capability=wifi.radio (unprovisioned)" },
                { time: "12:04:09", source: "scourged", level: "info", text: "job job-20261209-04 phase=commit receipt=rcpt-20261209-04" },
                { time: "12:04:10", source: "scourge-logd", level: "info", text: "dump requested redacted=true ssid=[redacted]" }
            ]
        }
    }

    function settings() {
        return [
            { name: "Package mode", rows: [
                { id: "package-mode", title: "Execution mode", value: "Permissioned", detail: "MICOM grants enforced" },
                { id: "root-shell", title: "Root shell", value: "Available", detail: "Owner tool under Diagnostics" }
            ]},
            { name: "Trust & sources", rows: [
                { id: "trust-keys", title: "Owner keys", value: "1 key", detail: "7F3A:9C21 · Ed25519" },
                { id: "unsigned", title: "Unsigned bundles", value: "Per plan", detail: "Chosen per bundle in the dialog; off by default" },
                { id: "bundle-source", title: "Bundle source", value: "USB", detail: "/media · /run/media · /mnt" }
            ]},
            { name: "Interface", rows: [
                { id: "theme", title: "Theme", value: ScourgePrefs.themeLabel, detail: "Click to cycle: Follow stock · Day · Night" },
                { id: "type", title: "Text size", value: ScourgePrefs.textSizeLabel, detail: "Click to cycle: Stock · Small · Large" }
            ]},
            { name: "Registry & recovery", rows: [
                { id: "registry", title: "Registry revision", value: "42", detail: "2 fixed pages · 12 cells · generation coherent" },
                { id: "recovery", title: "Recovery state", value: "Clean", detail: "no pending journal" }
            ]},
            { name: "Logging", rows: [
                { id: "log-level", title: "Log level", value: "Info", detail: "bounded local logs" },
                { id: "retention", title: "Retention", value: "30 days", detail: "redaction on dump" }
            ]},
            { name: "About", rows: [
                { id: "about", title: "SCOURGE UI", value: "0.8.0/dev", detail: "offline-validated · car pending" },
                { id: "license", title: "License", value: "AGPL-3.0-only", detail: "platform package" }
            ]}
        ]
    }

    function errorCards() {
        return {
            daemon_unavailable: {
                code: "daemon_unavailable", title: "Package manager unavailable",
                changed: "Nothing — no request reached the manager.",
                unchanged: "Packages, layout and receipts are unchanged.",
                next: "Start scourged and retry. Browsing stays available.",
                primary: "Retry", secondary: "Back to Packages"
            },
            registry_corrupt: {
                code: "registry_corrupt", title: "Registry generation is corrupt",
                changed: "Nothing — the corrupt generation was not published.",
                unchanged: "Installed bytes, receipts and owner data are unchanged.",
                next: "Rebuild the registry in Layout, then verify both pages and their 12 cells.",
                primary: "Open Layout", secondary: "Close"
            },
            bundle_invalid: {
                code: "bundle_invalid", title: "Bundle could not be read",
                changed: "Nothing — the bundle was rejected before planning.",
                unchanged: "Installed packages and layout are unchanged.",
                next: "Re-copy the signed bundle from the USB stick, then plan again.",
                primary: "Choose another bundle", secondary: "Close"
            },
            insufficient_space: {
                code: "insufficient_space", title: "Not enough free space",
                changed: "Nothing — the plan blocked before the first mutation.",
                unchanged: "Packages, layout, backups and receipts are unchanged.",
                next: "Free at least 418 MB on /rw_data. There is no override.",
                primary: "Retry preflight", secondary: "Close"
            },
            signature_failure: {
                code: "signature_failure", title: "Signature verification failed",
                changed: "Nothing — the bundle was not trusted or opened for apply.",
                unchanged: "Installed packages and the registry are unchanged.",
                next: "Use a signed bundle from an owner-approved key. Install-anyway is never offered.",
                primary: "Choose another bundle", secondary: "Close"
            },
            interrupted_job: {
                code: "interrupted_job", title: "Previous job was interrupted",
                changed: "Unknown until the journal and receipt are checked.",
                unchanged: "Do not retry or re-plan until recovery reports a clean state.",
                next: "Check receipt and rollback state in Diagnostics, then plan again if clean.",
                primary: "Open Diagnostics", secondary: "Close"
            }
        }
    }

    function inbox() {
        return [
            { title: "Plan ready to apply — WiFi 0.9.0",
              body: "4 hard warnings · multi-step migration · registry rev 42",
              tone: "accent", badge: "Review", action: "plan" },
            { title: "Adopt blocked — 1 modified managed file",
              body: "Battery · 4 of 5 managed files match · no writes were made",
              tone: "danger", badge: "Inspect", action: "adoption" },
            { title: "Job finished while you were away — WiFi 0.9.0",
              body: "Receipt rcpt-20261209-04 · reboot required persists",
              tone: "warning", badge: "Open", action: "job" }
        ]
    }

    function systemStrip() {
        return [
            { label: "Daemon", value: "up 2h 14m" },
            { label: "Storage", value: "3.1 GB free" },
            { label: "Receipt", value: "WiFi 0.9.0" },
            { label: "Sources", value: "1 key · off" }
        ]
    }

    function explain(key) {
        if (key === "protected") {
            return {
                title: "Protected platform package",
                width: 678,
                body: "Protected packages are image-baked or manager-owned platform components. They can be inspected and verified, but not uninstalled from this UI.\n\nSCOURGE UI and Sigfree are protected. Removing them is a recovery-image action, not a package action.",
                primary: "Close"
            }
        }
        if (key === "legacy") {
            return {
                title: "Legacy install",
                width: 678,
                body: "Legacy install files were written by an old USB installer and have no manager receipt. They are unmanaged.\n\nAdoption detects the catalogued files, verifies every managed hash, snapshots the exact inventory and writes a legacy-adopted receipt. Adoption is not install: it starts nothing and changes no managed bytes.",
                primary: "Close"
            }
        }
        if (key === "deprecated") {
            return {
                title: "Deprecated package",
                width: 678,
                body: "Old WiFi is superseded by the maintained wifi package and is never adoptable. The historical packages/migrate tool is quarantined (docs/38 §3.1): if old WiFi is present, STOP and preserve state; do not build or run it.\n\nRollback restores Wifi1b, not old WiFi. Do not reuse an already-built legacy migrate stick.",
                primary: "Close"
            }
        }
        return {
            title: "Unverified trust",
            width: 678,
            body: "This record has no verified signature or manager receipt. It is either a legacy install or a deprecated record; it is not an installable bundle.",
            primary: "Close"
        }
    }
}
