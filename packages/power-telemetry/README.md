# Power Telemetry

`power-telemetry` is the single passive reader for Ioniq 5 Gen5W power/vehicle
data.  It reads I-CAN frames, polls only the needed cached M-CAN frames via
the factory micom helper, listens to the navigation compass signal, and
publishes one fixed record over:

- `/run/power-telemetry/feed.sock` (`AF_UNIX` `SOCK_SEQPACKET`), and
- loopback HTTP `127.0.0.1:8098` (`/health`, `/status`, `/snapshot`).

It writes no log file and no persistent data.  Full source map, decode
details, observed rates and the WiCAN/OBD comparison are in
[`docs/35-power-telemetry.md`](../../docs/35-power-telemetry.md).

## Status

WIP / offline-validated; deployed to the owner's car as a WIP 0.1.0 package
on 2026-12-16 with basic live status/feed checks; full on-car validation and
sign-off pending. The 2026-12-22 feed-parsing hardening is offline/vcan-validated
only; the exact rebuilt manifest is not recorded as car-deployed. The package
is not installed by this document. See `docs/38-installation-and-migration.md`
for the manager-first install/migration flow.

## Build and test

```sh
sh scripts/build_bundle.sh    # out/bundle/power-telemetry
make test                     # decode host test + vcan test (skips without vcan)
```

The manifest copies the unit's hash-pinned vendor `/usr/bin/dbus-send` to the
package's `bin/CANService` through the manager's `vendor-copy` system change,
matching the Battery whitelist mechanism.  No vendor bytes are committed.

Service: `power-telemetryd.service` (loopback 8098, `RuntimeDirectory=power-telemetry`).
Capability: provides `scourge.power-telemetry@1`.
