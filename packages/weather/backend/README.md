# Weather backend (work in progress)

First-party Go HTTP service for a separately labelled SCOURGE weather view. It
fetches independent public Open-Meteo forecast data and accepts approximate
coordinates; it has no vehicle integration or location discovery. The optional
HTTP control queue is an in-memory command queue for a client UI and does not
issue vehicle commands. A standalone first-party Qt Quick page is in
`../ui/WeatherPage.qml`; managed package and Home adapter integration remain
pending.

Run and test from this directory with `go run .` and `go test ./...`. The
service uses loopback by default. See `main.go` for routes and environment
configuration.

Run the page contract checks with
`python3 -m unittest discover -s ../ui -p 'test_*.py' -v`.
