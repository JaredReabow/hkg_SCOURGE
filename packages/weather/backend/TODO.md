# Weather backend feature status

- [x] Fetch and normalize a public forecast with bounded response size and caching.
- [x] Test the Go service with local fixtures and build a Linux x86-64 executable.
- [x] Port a standalone first-party Weather page with local-only HTTP and attribution.
- [x] Build a schema-2 managed package and Home adapter offline for review.
- [ ] Validate the bundle with the Scourge manager parser on the target firmware.
- [ ] Validate the upstream package on the owner's parked head unit.
- [x] Resolve automatic forecast location from a recent GPS fix and retain a manual override.
- [x] Route outbound Open-Meteo requests through required `scourge-proxy` loopback CONNECT with no direct fallback (host validation only; shared proxy interface policy applies).
- [x] Remove unused `/control/` endpoints from the public Weather package.
- [ ] Verify LocationManager access from the managed Weather service and both location modes on the head unit.
