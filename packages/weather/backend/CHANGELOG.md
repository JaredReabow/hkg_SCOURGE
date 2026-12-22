# Weather backend changelog

## 0.2.3 — 2026-12-23

- Corrected tile/page generation and open/close adapter wiring, and made the page follow the adapter viewport.
- Serve cached stale forecasts with HTTP 200 and `stale: true` so vendor Qt 5.4 XHR can read them; reject incomplete current readings.
- Route outbound Open-Meteo requests through the required shared `scourge-proxy` loopback HTTP CONNECT listener (`127.0.0.1:18080`), with no ambient proxy use, redirect following, or direct fallback. Removed the Weather-specific interface binding and `WEATHER_EGRESS_INTERFACES`.
- Remove the unused `/control/` session/action/next/ack endpoints and `open_reboot` action from the public Weather package.
- Aligned bundle, backend and UI versions; added SPEC, package gitignore, SPDX `go.mod`, fixed-listener docs, and deterministic `-buildvcs=false` packaging.
- Validated vendor Qt 5.4.1 `qmllint`/`qmlscene` page lifecycle in the compat-kernel research VM; head-unit install remains pending.

## 0.1.7 — 2026-12-18

- Added vehicle GPS location, persistent manual city selection, and unavailable-fix feedback. The location list scrolls within the available display height. Host validation only.

## 0.1.6 — 2026-12-17

- Accept valid global coordinates for selected-city forecasts.
- Add 18 selectable cities across Australia, the UK, USA, Canada, Germany, and France.
- Save the selected city across page restarts and add an offline-built managed bundle draft.
- Vehicle installation and manager parsing remain unverified.

## 0.1.4 — 2026-12-17

- Add a bounded Open-Meteo forecast proxy, cache, health endpoint, and fixture tests.
- Keep the service on loopback; managed package and UI integration remain pending.
