# Weather app source (work in progress)

**Target:** Ioniq 5 Gen5W_L, firmware `NE_E.EUR.S5W_L.001.001.260128`.
This directory contains a first-party Go forecast backend and a standalone
Qt Quick 2.0 page. The page shows named cities in Australia, the UK, US,
Canada, Germany, and France; it does not infer
the vehicle's location. Both components use a loopback HTTP contract. They
are source for a future managed SCOURGE package, not an installable package
yet: no manifest, service unit, or Home adapter is supplied here.

The owner's separate integration has displayed Weather on a head unit and a
manual refresh returned a forecast. These upstream files have host tests and
Linux x86-64 build checks only; they have not been installed as an upstream
managed package on a car. The distinction matters for release status.

## Build and verify

```sh
cd packages/weather/backend
go test ./...
go vet ./...
GOOS=linux GOARCH=amd64 go build -o /tmp/scourge-weather .
cd ../..
python3 -m unittest discover -s weather/ui -p 'test_*.py' -v
```

The Go service binds to loopback by default. The UI starts hidden and exposes
`open()`, `close()`, and `closed()` for a future host adapter. See
`backend/README.md` for endpoint details. The page displays a clear stale or
unavailable state when the public forecast cannot be fetched.

The city button offers eighteen locations across six countries. Choosing one immediately
requests that city's coordinates from the public forecast backend and saves
the selection with Qt's local Settings store. A missing or invalid saved index
defaults to Sydney. The `Qt.labs.settings 1.0` module is a runtime dependency;
the revised page has host source tests but has not yet been validated on the
target head unit.
