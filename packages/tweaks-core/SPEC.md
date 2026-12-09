# SPEC — Tweaks core backend (TS1 scaffold)

## Target

| Item | Value |
|---|---|
| Vehicle | Hyundai Ioniq 5 Gen5W_L |
| Firmware | `NE_E.EUR.S5W_L.001.001.260128` |
| Role | shared privileged backend for the split Tweaks packages |
| Data | `/rw_data/tweaks` (sole writer) |
| Unit | `tweaks-core.service` |
| API | `127.0.0.1:8091` |
| Status | TS1 WIP, offline-only; not car-validated |

## Scope

- Preserve the frozen monolith's display, DST, OTA and disclaimer primitives.
- Keep the process on the SMACK floor label `_` and the existing SMICOM helper
  path.
- Expose the existing HTTP surface while the host/modules are split.
- Do not add a HomeScreen tile or patch shared QML.

## Non-goals in this checkpoint

- Reboot extraction (TS5; `/reboot` is no longer served by core).
- Per-module daemons and contributions.
- Managed schema-2 manifest, signed bundle, installer, migration.
- Any car-validation claim.

## Build

```sh
sh scripts/build_payload.sh
```

`SKIP_PERSIST=1` builds the host-only binary set when the vendor rootfs is not
available. The device build requires the vendor 2.25/glibc PCL helper.
