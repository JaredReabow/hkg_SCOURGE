# Weather backend (work in progress)

First-party Go HTTP service for a separately labelled SCOURGE weather view. It
fetches independent public Open-Meteo forecast data and accepts approximate
coordinates. The optional
HTTP control queue is an in-memory command queue for a client UI and does not
issue vehicle commands. A standalone first-party Qt Quick page is in
`../ui/WeatherPage.qml`; managed package and Home adapter integration remain
pending.

Run and test from this directory with `go run .` and `go test ./...`. The
service uses loopback by default. See `main.go` for routes and environment
configuration.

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
