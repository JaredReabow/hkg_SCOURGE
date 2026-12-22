# Weather app source (work in progress)

**Target:** Ioniq 5 Gen5W_L, firmware `NE_E.EUR.S5W_L.001.001.260128`.
This directory contains a first-party Go forecast backend and a standalone
Qt Quick 2.0 page. The page defaults to the vehicle GPS forecast and offers named cities in
Australia, the UK, US, Canada, Germany, and France as a manual override. Both components use a loopback HTTP contract. They
can be built into a draft managed SCOURGE bundle with the command below.

The owner's separate integration has displayed Weather on a head unit and a
manual refresh returned a forecast. These upstream files have host tests,
Linux x86-64 build checks, a host manager plan, and a compat-kernel research-VM
vendor Qt 5.4.1 smoke; they have not been installed as an upstream managed
package on a car. The distinction matters for release status.

## Build and verify

```sh
python3 packages/weather/build_bundle.py --out out/weather-gps-0.2.3
(cd packages/weather/backend && go test ./... && go vet ./...)
python3 -m unittest discover -s packages/weather/ui -p 'test_*.py' -v
python3 -m unittest discover -s packages/weather/package/tests -p 'test_bundle.py' -v
python3 packages/weather/package/tests/test_adapter_qt.py
```

The offscreen test requires Qt 6/qmake6 and uses only a loopback fixture and
isolated settings. A compat-kernel research VM smoke also ran vendor Qt 5.4.1
`qmllint` and `qmlscene` against the packaged page; physical head-unit
validation remains a separate gate. A host manager plan checks schema and
planning only; it does not apply the package or prove target behavior.

The Go service binds to a fixed loopback listener. Outbound Open-Meteo HTTP
traffic is routed through the required shared `scourge-proxy` package over its
loopback HTTP CONNECT listener (`127.0.0.1:18080`); the bundle declares
`scourge.proxy@1`, and the service unit orders after and wants
`scourge-proxy.service`. Weather does not use ambient proxy settings, follow
redirects, or fall back to a direct connection. The proxy owns the shared
default interface order (`usb0,wlan0`, preferring an active route) and
proxy-side DNS; no Bluelink/Hyundai API is used. The packaged adapter uses the
generation-1 `open()`/`close()` contract to drive the initially hidden UI. See
`backend/README.md` for endpoint details. The page displays a clear stale or
unavailable state when the public forecast cannot be fetched.

The location button offers Vehicle GPS and eighteen cities across six countries.
If the head unit has no recent 3D fix, the page asks the driver to refresh or
choose a city. In GPS mode, Open-Meteo receives coordinates rounded to 0.01°.
The app stores the chosen mode and manual city locally. Choosing one immediately
requests that city's coordinates from the public forecast backend and saves
the selection with Qt's local Settings store. A missing or invalid saved index
defaults to Sydney. The `Qt.labs.settings 1.0` module is a runtime dependency;
the revised page has host source and Qt 6 offscreen tests plus a compat-VM
vendor Qt 5.4.1 smoke, but has not yet been validated on the target head unit.
