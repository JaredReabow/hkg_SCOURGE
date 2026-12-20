# Connect UI source

SPDX-License-Identifier: AGPL-3.0-only

A source-only, inert QML Connect page shell. This is a clean-room interface contribution informed by the first-party ConnectPage.qml in the `gen5w-connect` source snapshot (HomeScreen UI, inspected 2026-12-18); that integrated file was not copied. This package contains no stock/OEM assets, firmware-specific paths, hashes, credentials, or executable command bridge.

The host must supply Qt Quick 2.0, assign read-only status/action data to `statusText` and `actions`, handle `refreshRequested`, and provide navigation/layout integration. When refresh finishes or fails, the host must set `refreshing` back to `false` so Refresh can be used again. Do not connect action rows to vehicle commands here. A separately reviewed host adapter must enforce authorization, capability checks, request identity, timeouts, and vehicle-specific safety policy. No installation or vehicle validation is included.
