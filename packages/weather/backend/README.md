# Weather backend (work in progress)

First-party Go HTTP service for a separately labelled SCOURGE weather view. It
fetches independent public Open-Meteo forecast data and accepts approximate
coordinates. The first-party Qt Quick page is in `../ui/WeatherPage.qml` and
is bundled with the generation-1 Home adapter; offline and research-VM
validation is documented in the package README, while head-unit installation
remains pending.

Run and test from this directory with `go run .` and `go test ./...`. The
service binds only to the fixed IPv4 loopback listener `127.0.0.1:48768` and
serves `/health` and `/weather`. The `/control/` endpoints are not part of this
package.

Outbound Open-Meteo HTTP requests use the explicit loopback `scourge-proxy`
HTTP CONNECT listener at `127.0.0.1:18080`. Ambient proxy settings and
redirects are refused, and there is no direct-connection fallback when the
proxy is unavailable. The proxy package provides `scourge.proxy@1`, owns the
shared default interface order (`usb0,wlan0`, preferring an active route), and
binds upstream DNS and TCP sockets with `SO_BINDTODEVICE`. Weather does not
read `WEATHER_EGRESS_INTERFACES` or bind interfaces itself, and it does not use
Bluelink/native Hyundai APIs. If the proxy is unavailable, the forecast is
unavailable or stale.

`GET /weather?location=gps` reads the stock LocationManager on the system
D-Bus via `/usr/bin/busctl`. It checks `GetGPSDiag` for a 3D fix no more
than 30 seconds old against the head unit's UTC clock, then reads
`GetCurrentPosition` as an ASCII longitude/latitude pair in a byte array.
The combined lookup has a two-second timeout and allows a single concurrent
lookup. Coordinates are rounded to 0.01° before querying Open-Meteo.
Weather responses and logs omit the GPS coordinates. Missing access,
malformed replies, or an unavailable fix return HTTP 503 with
`code: gps_unavailable`. The original manual `lat` and `lon` query is
unchanged. The runtime requires access to both read-only methods from the
managed Weather service account. Car validation of that access is pending.

Run the page contract checks with
`python3 -m unittest discover -s ../ui -p 'test_*.py' -v`.
