# Traffic backend (work in progress)

First-party Go HTTP proxy for public Transport for NSW incidents and Transport for London road disruptions. It returns a compact sanitized subset for a separately labelled SCOURGE
traffic view. It is independent of Hyundai authenticated traffic services and
does not inject data into vehicle systems. A standalone first-party Qt Quick
page is in `../ui/TrafficPage.qml`; managed package and Home adapter
integration remain pending.

Run and test from this directory with `go run .` and `go test ./...`. The
service binds to loopback by default and accepts an HTTPS feed source override;
see `main.go` for configuration and routes.

Run the page contract checks with
`python3 -m unittest discover -s ../ui -p 'test_*.py' -v`.

## Routes

- `GET /incidents` and `GET /incidents?location=nsw` use Transport for NSW Live Traffic.
- `GET /incidents?location=london` uses the public TfL Road Disruption API. Coverage is London only. The response reports the latest disruption modification time when available.
- `GET /health` reports the service version and NSW cache status.

Each source has an independent two-minute cache. London requests also wait two minutes between upstream attempts after a failure. `TRAFFIC_SOURCE_URL` overrides only the NSW feed.
