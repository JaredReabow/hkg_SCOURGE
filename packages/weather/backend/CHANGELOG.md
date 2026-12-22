# Weather backend changelog

## 0.1.8 — 2026-12-23

- Remove the unused `/control/` session/action/next/ack endpoints and `open_reboot` action from the public Weather package.
- Bind outbound Open-Meteo HTTP and DNS sockets to allowed non-cellular interfaces (default `wlan0`, override `WEATHER_EGRESS_INTERFACES`), refuse `rmnet*`/`wwan*`/`ncm*`, disable proxies, and never fall back to the default route. Host validation only; car validation remains pending.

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
