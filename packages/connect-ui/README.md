# Connect UI source

SPDX-License-Identifier: AGPL-3.0-only

**Status: WIP — schema-2 package skeleton, offline/contract-tested only; no command bridge; not car-validated.**

This is a read-only Qt Quick Connect page shell packaged as a WIP schema-2 package (`connect-ui`, version `0.1.0`). It ships a passive adapter `Page.qml`/`Tile.qml` and the `ConnectPage.qml` content shell; it has no daemon, service, network/process/file access, or vehicle command bridge.

Provenance: this is an independent implementation informed by the first-party `ConnectPage.qml` in the `gen5w-connect` source snapshot (HomeScreen UI, inspected 2026-12-18); no code was copied. Private Ioniq notes document the referenced source as `JaredReabow/gen5w-connect` commit `bb75793fcac310abc1a96a66380a18f13998d4e7`, with `ConnectPage.qml` blob `c79a7a5cceba64900bc32c8177849391a1a65b00`. The source license is **pending author confirmation** before merge (see `TODO.md`). This package contains no stock/OEM assets, OEM firmware hashes, credentials, or executable command bridge.

## Host contract

The host supplies Qt Quick 2.0, assigns read-only plain-text status/action data to `statusText` and `actions`, handles `refreshRequested`, and provides navigation/layout integration. The page never mutates `statusText` or `actions`; "read-only" is a page-side convention because QML properties remain host-writable.

`actions` is a JavaScript array of plain-text objects (not a `ListModel`); `null` entries are treated as `{}`. Fields:

| Field | Type | Default/fallback | Meaning |
|---|---|---|---|
| `id` | string | `"unknown"` | Technical identifier |
| `label` | string | `"Vehicle status"` | Tile title |
| `icon` | string | `"●"` | Short plain-text glyph/label |
| `status` | string | `"Available"` / `"Unavailable"` | Tile status line |
| `available` | bool | `false` | Availability indicator |
| `source` | string | `"unknown"` | Technical source |
| `updated` | string | `"unknown"` | Technical update text |

All host-supplied text is rendered with `Text.PlainText`; rich-text markup is not interpreted.

When refresh finishes, fails, or times out, the host must set `refreshing` back to `false` so Refresh can be used again. The page has no timeout or reset of its own.

`Page.qml` is passive adapter content: it exposes `qmlGeneration: 1`, `entry`, `pageHost`, `closeRequested`, `refreshing`, and `refreshRequested` (signal only). The platform adapter owns `y=90`/`h=630`, visibility, focus, the input shield, and foreground close hooks. A separately reviewed host adapter must supply real data and enforce authorization, capability checks, request identity, timeouts, and vehicle-specific safety policy. Do not connect action rows or refresh handling to vehicle commands here.

Not done yet (future integration): real host data/navigation wiring; head-unit styleguide conformance (`HomeThemeHelper`/`QText`/`Q_ThemeImage`, day/night, localization, release beep, slide-out cancel, enlarged touch targets); vendor Qt 5.4/VM rendering and car validation; provenance confirmation. `ui/contributions.json` is not applicable (no Tweaks/Network host contribution). See `TODO.md`.
