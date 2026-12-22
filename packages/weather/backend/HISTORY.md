# Weather backend history

- 2026-12-17: Ported the first-party Go forecast proxy and its host tests from the owner integration work into an upstream review branch. No OEM UI or firmware material was copied.
- 2026-12-17: Added global selected-city weather coverage, persistent selection, and a host-built schema-2 bundle draft. The change was reviewed by the owner; target installation is pending.
- 2026-12-18: Added the bounded GPS forecast lookup and persistent location mode. Car validation is pending.
- 2026-12-23: Removed the unused Weather `/control/` plane and routed outbound Open-Meteo HTTP through the shared `scourge-proxy` loopback CONNECT listener with no direct fallback. Host validation only; car validation is pending.
