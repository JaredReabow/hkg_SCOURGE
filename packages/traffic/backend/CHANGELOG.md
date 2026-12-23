# Traffic backend changelog

## 0.3.3 — 2026-12-23

- Adopt the standard `scourge-proxy` loopback HTTP CONNECT transport for upstream HTTPS and proxy-side DNS. Remove package-specific interface binding and every direct-dial fallback while preserving the production host allowlist, TLS verification, and redirect restrictions.
- Report loopback proxy health and selected-interface/route readiness, and add real loopback CONNECT+TLS integration tests plus proxy-refusal, environment-proxy, malformed-response, and direct-dial refusal coverage.

## 0.3.2 — 2026-12-22

- Allowlist production feed hosts to `data.livetraffic.com` for NSW and `api.tfl.gov.uk` for London. Reject other hosts, explicit ports, non-HTTPS schemes, and userinfo before starting the service. Keep loopback fixture sources behind an internal test-only constructor.

## 0.3.1 — 2026-12-22

- Bind upstream HTTPS and DNS to an explicitly approved non-cellular interface (`usb0`, `wlan0`, `wlan1`, or `bnep<number>` Bluetooth PAN), disable environment proxies, restrict redirects, and fail closed with a clear 503 when the approved path is unavailable.
- Apply the two-minute failure retry gate to both feeds, honour request cancellation while waiting for a refresh, and set HTTP server timeouts.
- Skip non-Point NSW geometries, reject trailing JSON, compute the London update time from accepted disruptions, harden GPS diagnostic parsing, and narrow the automatic NSW boundary.
- Make the Traffic page fit the 630 px usable viewport, surface backend egress errors, reject the unsupported IPv6 loopback alias, improve plain-text handling and button accessibility, and fix London road location lines.

## 0.3.0 — 2026-12-18

- Add automatic feed selection from a current vehicle GPS fix and keep manual NSW and London controls.

## 0.2.0 — 2026-12-17

- Add a London selector and normalize live Transport for London road disruptions.
- Keep separate source caches and bound TfL retries.

## 0.1.2 — 2026-12-17

- Add a bounded public NSW incident feed proxy, cache, health endpoint, and fixture tests.
- Keep the service independent of Hyundai authenticated traffic services; managed package and UI integration remain pending.
