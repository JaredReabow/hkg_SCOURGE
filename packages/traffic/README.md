# Traffic app source (work in progress)

**Target:** Ioniq 5 Gen5W_L, firmware `NE_E.EUR.S5W_L.001.001.260128`.
This directory contains a first-party Go feed service for public NSW incidents and London road disruptions and a standalone Qt Quick 2.0 page. It is independent of Hyundai's
authenticated live traffic service and does not feed incidents into AppNavi.
No manifest, service unit, or Home adapter is supplied yet, so this is not an
installable managed package.

The owner's separate integration has displayed Traffic on a head unit. These
upstream files have host tests and Linux x86-64 build checks only; they have
not been installed as an upstream managed package on a car.

## Build and verify

```sh
cd packages/traffic/backend
go test ./...
go vet ./...
GOOS=linux GOARCH=amd64 go build -o /tmp/scourge-traffic .
cd ../..
python3 -m unittest discover -s traffic/ui -p 'test_*.py' -v
```

The Go service binds its inbound listener to loopback and sends outbound HTTPS
through the standard `scourge-proxy` loopback HTTP CONNECT transport. The proxy
owns DNS and approved-interface binding; Traffic refuses direct-dial fallback.
The UI starts hidden and exposes `open()`, `close()`, and `closed()` for a future
host adapter. Production feed hosts are allowlisted to `data.livetraffic.com`
for NSW and `api.tfl.gov.uk` for London. See `backend/README.md` and
`docs/40-scourge-proxy.md` for egress and endpoint details. Source licence/terms,
adapter/layout integration, managed-package capability wiring, and head-unit
validation remain pending.
