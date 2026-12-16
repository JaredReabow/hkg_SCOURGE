# Traffic backend (work in progress)

First-party Go HTTP proxy for the public Transport for NSW incident GeoJSON
feed. It returns a compact sanitized subset for a separately labelled SCOURGE
traffic view. It is independent of Hyundai authenticated traffic services and
does not inject data into vehicle systems. A standalone first-party Qt Quick
page is in `../ui/TrafficPage.qml`; managed package and Home adapter
integration remain pending.

Run and test from this directory with `go run .` and `go test ./...`. The
service binds to loopback by default and accepts an HTTPS feed source override;
see `main.go` for configuration and routes.

Run the page contract checks with
`python3 -m unittest discover -s ../ui -p 'test_*.py' -v`.
