# Traffic backend changelog

## 0.3.0 — 2026-12-18

- Add automatic feed selection from a current vehicle GPS fix and keep manual NSW and London controls.

## 0.2.0 — 2026-12-17

- Add a London selector and normalize live Transport for London road disruptions.
- Keep separate source caches and bound TfL retries.

## 0.1.2 — 2026-12-17

- Add a bounded public NSW incident feed proxy, cache, health endpoint, and fixture tests.
- Keep the service independent of Hyundai authenticated traffic services; managed package and UI integration remain pending.
