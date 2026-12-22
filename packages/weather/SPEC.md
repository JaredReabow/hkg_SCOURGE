# SPEC — Weather app for Ioniq 5 Gen5W (260128)

## 1. Target and status

- Firmware: `NE_E.EUR.S5W_L.001.001.260128` on x86-64 Linux.
- UI: Qt Quick 2.0 inside the AppHomeScreen schema-2 adapter.
- Status: draft WIP, offline/VM validation only. Host manager planning and a
  compat-kernel research-VM smoke with vendor Qt 5.4.1 `qmlscene` are covered;
  target installation, LocationManager access, and persistent-settings
  behavior on the head unit remain unvalidated.

## 2. Goals

1. Show a three-day Open-Meteo forecast for a manually selected city or a
   fresh vehicle GPS position.
2. Persist the selected mode and city locally across page restarts.
3. Keep forecast HTTP traffic on the fixed loopback listener
   `127.0.0.1:48768`; the backend alone contacts Open-Meteo.
4. Package the backend, page, generation-1 tile/page adapter, icon, and
   systemd unit as a draft schema-2 bundle that requires `scourge.proxy@1`.

## 3. Location and forecast contract

- Manual requests use `GET /weather?lat=<decimal>&lon=<decimal>`.
- GPS requests use `GET /weather?location=gps` and require a recent 3D fix.
- GPS coordinates are rounded to 0.01 degrees before the upstream request and
  are omitted from forecast responses and logs.
- A failed refresh with cached data returns HTTP 200 with the complete
  forecast body marked `stale: true` and an explanatory `error`; vendor Qt
  5.4 `XMLHttpRequest` exposes HTTP 503 with an empty body. The UI displays the
  expired forecast with a warning. An uncached failure returns HTTP 503, and
  `gps_unavailable` remains an error, not a forecast.
- Current temperature, humidity, weather code, and wind fields must all be
  present and non-null; incomplete upstream readings are rejected.
- Outbound Open-Meteo HTTP requests use the shared `scourge-proxy` loopback
  HTTP CONNECT listener on `127.0.0.1:18080`; ambient proxy environment
  variables and redirects are refused, and there is no direct-connection
  fallback when the proxy is unavailable. The package declares
  `scourge.proxy@1`, and its unit orders after and wants
  `scourge-proxy.service`. The proxy owns the shared default interface order
  (`usb0,wlan0`, preferring an active route), `SO_BINDTODEVICE` enforcement,
  and proxy-side DNS. Weather does not bind interfaces itself or configure a
  Weather-specific interface list. No native Bluelink/Hyundai API is used.

## 4. Adapter contract

- Current main's `UiTile` schema owns an optional `qml_generation` value
  defaulting to 1. This manifest omits it so it stays compatible with the
  author branch base and publishes generation 1 through the adapter registry;
  both tile and page declare the matching `property int qmlGeneration: 1`.
- The adapter owns the clipped content viewport. Packaged QML follows its
  parent width and height, with 1920×630 and 1280×630 host test coverage.
- The wrapper page opens and closes the inner WeatherPage and forwards the
  inner close notification through `closeRequested()`.

## 5. Validation boundary

Host tests, loopback HTTP fixture tests, Qt 6 offscreen tests, bundle checks,
a host manager plan, and a compat-kernel research-VM smoke with vendor Qt
5.4.1 `qmllint`/`qmlscene` do not prove package application, stock-kernel
fidelity, or physical head-unit integration. Those remain separate gates.
