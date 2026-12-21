# Tweaks core backend (WIP)

**Status: schema-2 provider manifest, manager-plan/apply validated offline;
not car-validated.**

Shared privileged backend for the split Tweaks packages. It owns the existing
display/DST/OTA primitives and is the authority for `/rw_data/tweaks` in the
target split; per docs/25 §2.6.1 it also owns the `/rw_data/tweaks/debloat`
state tree and delegates only fixed-argv plugin helpers for exact snapshot and
restore. It provides `tweaks.core@1` to the host and modules.

- package id: `tweaks-core` (schema 2, class `runtime`, scope `package`)
- binary: `/app/share/scourge/packages/tweaks-core/bin/tweaks-core`
- wrandr wrapper: `/app/share/scourge/packages/tweaks-core/bin/wrandr`
- unit: `/etc/systemd/system/tweaks-core.service`
- API: `127.0.0.1:8091`; `GET/POST /control/<id>` for the docs/26 control ids
  and `/v1/apply` (POST body, or GET `?payload=<urlencoded JSON>` fallback)
- `/reboot` is not served by core; Reboot is independent on 8092
- no UI tile, no shared HomeScreen QML patch
- data: `/rw_data/tweaks` is created at runtime and is not purged on removal
- DLT controls: `GET/POST /control/dlt.context` (live context options/metadata
  from `dlt-control -u -j localhost`, runtime memory selection) and
  `dlt.level` (`dlt-control -u -l <level> -a <APID> -c <CTID> localhost`,
  levels 0..6). Config keys `dlt_control_path` (`/usr/bin/dlt-control`) and
  `dlt_log_dir` (`/log_data/dltlog`) default when absent. Levels are
  runtime-only: `/rw_data/dlt/dlt.conf` is never edited and DLT writes do not
  rewrite `config.conf`. Footprint metadata read-only scans the newest up to
  32 `.dlt` files (30 s cache). WIP: offline + host tests + Mode C research VM
  probes with fake `dlt-control` (`1797372626295855379`) and real vendor
  `dlt-daemon`/`dlt-system`/`dlt-control` (`1797373196692846077`, synthetic
  offline log), plus combined A2/A3/E1/E9 run `1797375290091977976`; not
  car-validated.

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


## Debloat plugin controls (WIP, VM-tested)

The seven persistent debloat plugins (`tweaks-debloat-preload`,
`dlt-throttle`, `home-qml`, `plugin-trim`, `smack-cache`, `systemd-tune`,
`ui-gate`) contribute toggles `debloat.<short>.enabled` in group `Debloat`
(`allow_driving: true`): six default active, while
`tweaks-debloat-systemd-tune` is marked BREAKS UI LOAD — DO NOT USE, defaults
off, and core records a fresh install as `off` without running its helper
instead of auto-enabling it. The core
persists per-plugin state and snapshots under `/rw_data/tweaks/debloat/<short>/`
and invokes the package-owned fixed helper path
`/app/share/scourge/packages/<id>/bin/debloat-apply.sh enable|disable`.
Core reconciliation runs at startup and on the main loop: installing a
default-active plugin applies it, a default-inactive plugin is recorded off
without running its helper, while removing the package causes the runtime restore
copy under `/rw_data/tweaks/debloat/<short>/apply.sh` to restore exact
original bytes/modes/owners/xattrs and remove the state tree. Debloat helper
logs stay under `/log_data`; core's daemon log remains its existing path.

Offline evidence: `packages/common/test_debloat_plugins.py` (helpers, exact
xattr restore, wrapper JIT/stock-arg launch, core loopback controls, uninstall
cleanup), `packages/common/test_tweaks_platform_plan.py` (real manager
plan/apply/remove of all seven packages) and `packages/common/test_manifest_conformance.py`.
Mode V vendor-systemd-225 lab fixture `tweaks-debloat-plugins` run
`1797430031301218481` PASS is the pre-narrowing baseline (narrowed VM rerun
pending; disposable overlay). Parked-car manager apply/remove, control API,
helper exact restore and a narrowed two-plugin clean reboot were validated on
2026-12-16; full seven-plugin clean-boot validation remains pending.
