# Traffic backend (work in progress)

First-party Go feed service for public Transport for NSW incidents and Transport for London road disruptions. It returns a compact sanitized subset for a separately labelled SCOURGE
traffic view. It is independent of Hyundai authenticated traffic services and
does not inject data into vehicle systems. A standalone first-party Qt Quick
page is in `../ui/TrafficPage.qml`; managed package and Home adapter
integration remain pending.

Run and test from this directory with `go run .` and `go test ./...`. The
service binds to loopback by default. NSW accepts an allowlisted HTTPS feed
source override; see the source host policy below.

## Network egress policy

Upstream HTTPS uses the standard `scourge-proxy` service through an explicit
HTTP CONNECT tunnel to `127.0.0.1:18080`. `TRAFFIC_PROXY_ADDR` and
`TRAFFIC_PROXY_STATUS_ADDR` default to `127.0.0.1:18080` and
`127.0.0.1:18081`; overrides must be numeric loopback IPv4 endpoints and are
intended for isolated tests. The proxy owns the approved interface allowlist
(`usb0`, `wlan0`, `wlan1`, and `bnep<number>`), route-active failover,
proxy-side DNS, and Linux `SO_BINDTODEVICE`. Traffic no longer accepts
`TRAFFIC_EGRESS_IFACE` or binds interfaces itself.

The Go transport dials only the configured loopback proxy, performs CONNECT
before TLS, verifies TLS itself, ignores environment proxies, and refuses every
direct or plain-HTTP dial. Redirects must remain on the same HTTPS host. A
missing proxy, CONNECT refusal, or proxy-side DNS/interface failure returns HTTP
503 with a distinct error message, including during the failure retry cooldown;
other upstream failures also return 503 without a policy-specific message. No
path falls back to the system default route. `/health` reads the proxy status
endpoint and reports `egressProxy`, the selected `egressInterface`,
`egressReady`, and `egressRouteReady`.

This is not a transparent firewall: Traffic must always use this client. The
future managed package must require `scourge.proxy@1` and order its service
after/wants `scourge-proxy.service`. The proxy requires root or `CAP_NET_RAW`;
proxy packaging and car validation remain WIP. See `docs/40-scourge-proxy.md`.

## Source host policy

Production feed hosts are allowlisted per source:

- NSW, including `TRAFFIC_SOURCE_URL`: `data.livetraffic.com`
- London: `api.tfl.gov.uk`

`TRAFFIC_SOURCE_URL` can override only the NSW path and query on the allowlisted
NSW host over HTTPS with no userinfo or explicit port. Any other host, port,
scheme, or userinfo value fails startup. The London host is fixed in the
service. The Go tests use loopback `httptest` TLS servers, a test-only CONNECT
proxy, and an internal target-check bypass; the installed service cannot opt
into any of those test paths.

Run the page contract checks with
`python3 -m unittest discover -s ../ui -p 'test_*.py' -v`.

## Routes

- `GET /incidents` and `GET /incidents?location=nsw` use Transport for NSW Live Traffic.
- `GET /incidents?location=london` uses the public TfL Road Disruption API. Coverage is London only. The response reports the latest disruption modification time when available.
- `GET /health` reports the service version, NSW cache status, and loopback
  egress proxy health, selected interface, and route readiness.

Each source has an independent two-minute cache and waits two minutes between
upstream attempts after a failure. `TRAFFIC_SOURCE_URL` overrides only the NSW
feed path and query on `data.livetraffic.com`. The loopback HTTP server also
sets read-header, read, write, and idle timeouts.


## Vehicle GPS selection

On open and refresh, the page checks the proxy's local `GET /location` route
before requesting a feed in Auto mode. The proxy uses the stock system D-Bus
LocationManager through `/usr/bin/busctl`. It requires a 2D or 3D diagnostic
fix and a diagnostic UTC timestamp within 30 seconds, then checks the
longitude and latitude from the position call. Both calls share a two-second
deadline. The route returns only availability, coverage, and a feed ID or a
status message. Vehicle coordinates are neither returned nor sent to any
traffic provider. Manual selection is available when GPS or D-Bus is
unavailable and for areas outside automatic coverage.

The NSW and London selectors use conservative geographic windows. Automatic
selection near their boundaries and in outlying areas may require using the
manual control. Head-unit permissions, GPS behavior, and UI layout still
require vehicle validation.
