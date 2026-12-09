# Tweaks core backend (WIP)

**Status: TS1 scaffold, WIP/offline-only. Not car-validated.**

Shared privileged backend for the split Tweaks packages. It owns the existing
display/DST/OTA primitives and remains the sole writer of `/rw_data/tweaks` in
the target split. The current source is the frozen monolith daemon copied
forward so behavior does not change while the host, modules and Reboot are
split out in later checkpoints.

- binary: `/rw_data/tweaks/tweaks-core`
- unit: `tweaks-core.service`
- API: `127.0.0.1:8091`; `GET/POST /control/<id>` for the docs/26 control ids
- `/reboot` is not served by core; Reboot extraction is TS5
- no UI tile, no shared HomeScreen QML patch
- no installer/managed manifest in this checkpoint; the package-platform lane
  owns bundle/install integration

```sh
sh scripts/build_payload.sh
sh tests/test_core.sh
```

The copy is deliberately WIP: it still contains monolithic configuration and
idle Reboot state fields until the Reboot extraction and module split land.
The `/reboot` endpoint is removed from core; Reboot is not functional here.
Do not treat this as a finished package.
