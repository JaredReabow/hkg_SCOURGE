# Tweaks core backend (WIP)

**Status: schema-2 provider manifest, manager-plan/apply validated offline;
not car-validated.**

Shared privileged backend for the split Tweaks packages. It owns the existing
display/DST/OTA primitives and is the sole writer of `/rw_data/tweaks` in the
target split. It provides `tweaks.core@1` to the host and modules.

- package id: `tweaks-core` (schema 2, class `runtime`, scope `package`)
- binary: `/app/share/scourge/packages/tweaks-core/bin/tweaks-core`
- wrandr wrapper: `/app/share/scourge/packages/tweaks-core/bin/wrandr`
- unit: `/etc/systemd/system/tweaks-core.service`
- API: `127.0.0.1:8091`; `GET/POST /control/<id>` for the docs/26 control ids
  and `/v1/apply` (POST body, or GET `?payload=<urlencoded JSON>` fallback)
- `/reboot` is not served by core; Reboot is independent on 8092
- no UI tile, no shared HomeScreen QML patch
- data: `/rw_data/tweaks` is created at runtime and is not purged on removal

```sh
SKIP_PERSIST=1 sh scripts/build_payload.sh
sh tests/test_core.sh
```

The unit starts the installed binary, not a `/rw_data` copy. `wrandr` is part
of this package. The copy is deliberately WIP: it still contains monolithic
configuration and idle Reboot state fields until the full module split lands.
Do not treat this as a finished package.

Regenerate the pinned manifest hashes after changing payload bytes:

```sh
python3 packages/common/test_tweaks_platform_plan.py --write-manifests
```

The owner requires Tweaks controls (including night-mode actions) to remain
usable while the vehicle is moving; the control API does not consult the
migration/adoption Park state. Adoption, package install/remove and the split
migration remain parked-gated. Config is schema version 3; existing v2 keys are
preserved and migrated on load.
