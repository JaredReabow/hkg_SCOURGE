# Traffic backend history

- 2026-12-17: Ported the first-party Go incident proxy and its host tests from the owner integration work into an upstream review branch. No OEM UI or firmware material was copied.
- 2026-12-17: Added the London selector and Transport for London disruption feed alongside the existing NSW feed.
- 2026-12-18: Added automatic region selection using read-only LocationManager calls. Host validation only.
- 2026-12-22: Added suggested fail-closed non-cellular egress binding, retry/cancellation hardening, parser/GPS fixes, and viewport/accessibility corrections. Host validation only; car egress and UI validation remain pending.
- 2026-12-22: Allowlisted production feed hosts to the NSW and TfL public endpoints and kept loopback fixture sources test-only. Host validation only.
- 2026-12-23: Adopted the standard `scourge-proxy` CONNECT transport and removed package-specific interface binding. Host integration tests only; proxy packaging, car egress, and UI validation remain pending.
