# Traffic backend feature status

- [x] Fetch and normalize public NSW incidents with bounded response size and caching.
- [x] Test the Go service with local fixtures and build a Linux x86-64 executable.
- [x] Port a standalone first-party Traffic page with local-only HTTP and attribution.
- [x] Add London road disruptions alongside NSW with separate caching.
- [ ] Add a managed package and Home adapter that hosts this page and backend.
- [ ] Validate the upstream package on the owner's parked head unit.
- [x] Add default GPS mode, current fix validation, and explicit manual selection outside automatic coverage.
- [x] Route upstream HTTPS and DNS through the standard `scourge-proxy` CONNECT transport, with fail-closed host integration tests.
- [x] Restrict production source hosts to the NSW and TfL public endpoints, with host validation tests.
- [ ] Declare `scourge.proxy@1` and proxy service ordering in the future managed package.
- [ ] Validate egress on the head unit: proves upstream traffic uses the approved interface while `rmnet_usb0` counters stay unchanged when the Pi path is unavailable.
- [ ] Resolve NSW/TfL licence/attribution terms and record the compliance decision.
- [ ] Validate GPS permissions, diagnostics, page rendering/layout, and egress on the head unit.
