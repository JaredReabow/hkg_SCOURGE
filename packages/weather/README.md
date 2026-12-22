# Weather app source (work in progress)

**Target:** Ioniq 5 Gen5W_L, firmware `NE_E.EUR.S5W_L.001.001.260128`.
This directory contains a first-party Go forecast backend and a standalone
Qt Quick 2.0 page. The page defaults to the vehicle GPS forecast and offers named cities in
Australia, the UK, US, Canada, Germany, and France as a manual override. Both components use a loopback HTTP contract. They
can be built into a draft managed SCOURGE bundle with the command below.

The owner's separate integration has displayed Weather on a head unit and a
manual refresh returned a forecast. These upstream files have host tests and
Linux x86-64 build checks only; they have not been installed as an upstream
managed package on a car. The distinction matters for release status.

## Build and verify

```sh
python3 packages/weather/build_bundle.py --out out/weather-gps-0.2.2
cd packages/weather/backend
go test ./...
go vet ./...
GOOS=linux GOARCH=amd64 go build -o /tmp/scourge-weather .
cd ../..
python3 -m unittest discover -s weather/ui -p 'test_*.py' -v
```

The Go service binds only to its fixed IPv4 loopback listener and exposes
forecast and health routes only. Outbound Open-Meteo HTTP and DNS sockets are
bound to `WEATHER_EGRESS_INTERFACES` (default `wlan0`) via `SO_BINDTODEVICE`;
proxies and default-route fallback are disabled, and `rmnet*`, `wwan*`, and
`ncm*` modem interfaces are refused. Any other interface requires an explicit
operator override and remains unvalidated on the car. The UI starts hidden and
exposes `open()`, `close()`, and `closed()` for a future host adapter. See
`backend/README.md` for endpoint details. The page displays a clear stale or
unavailable state when the public forecast cannot be fetched.

The location button offers Vehicle GPS and eighteen cities across six countries.
If the head unit has no recent 3D fix, the page asks the driver to refresh or
choose a city. In GPS mode, Open-Meteo receives coordinates rounded to 0.01°.
The app stores the chosen mode and manual city locally. Choosing one immediately
requests that city's coordinates from the public forecast backend and saves
the selection with Qt's local Settings store. A missing or invalid saved index
defaults to Sydney. The `Qt.labs.settings 1.0` module is a runtime dependency;
the revised page has host source tests but has not yet been validated on the
target head unit.
