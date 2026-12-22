# Tweaks core backend (WIP)

**Status: WIP. Offline/plan/apply/package tests pass; the owner-car parked
debloat evidence is limited (apply/remove, control API, exact restore and a
narrowed two-plugin clean reboot on 2026-12-16; all-seven reboots hung at the
Hyundai logo), not a general car-validation claim. The 2026-12-22 safety fixes
and bounded DLT options JSON are host/VM-tested only.** This package is WIP and
its install/migration path follows `docs/38-installation-and-migration.md`
(legacy USB routes deprecated).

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
  32 `.dlt` files (30 s cache). Options JSON is bounded and valid (UTF-8-safe
  truncation with a `__truncated__` marker) on overflow. WIP: offline + host
  tests + Mode C research VM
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

> **Hang risk:** the first all-seven car reboot hung at the Hyundai logo; a
> later all-seven reboot with the remaining five plugins still hung there with
> AppHomeScreen not shown. Only a narrowed two-plugin clean reboot passed.
> `tweaks-debloat-systemd-tune` is **BREAKS UI LOAD — DO NOT USE** and was
> uninstalled from the car 2026-12-21. Keep debloat controls off if stability
> matters; full seven-plugin clean-boot validation is pending.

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
Core reconciles debloat only in long-running daemon mode: installation of a
default-active plugin applies it, a default-inactive plugin is recorded off
without running its helper, and package removal uses the runtime restore copy
under `/rw_data/tweaks/debloat/<short>/apply.sh` to restore exact original
bytes/modes/owners/xattrs and remove the state tree. One-shot `--status`,
`--set` and `--once` modes never invoke helpers or mutate debloat state.
Helpers enforce strict payload identity, verify mode/ownership/xattrs, write
atomic per-file/per-plugin markers, re-apply changed payloads, and refuse an
unverified restore before clearing a snapshot (2026-12-22 host/VM-tested only).
Debloat helper logs stay under `/log_data`; core's daemon log remains its
existing path.

Offline evidence: `packages/common/test_debloat_plugins.py` (helpers, strict
payload identity, atomic markers, exact xattr restore, refusal to clear an
unverified snapshot, wrapper JIT/stock-arg launch, core loopback controls,
daemon-only reconciliation and uninstall cleanup),
`packages/common/test_tweaks_platform_plan.py` (real manager
plan/apply/remove of all seven packages) and `packages/common/test_manifest_conformance.py`.
Mode V vendor-systemd-225 lab fixture `tweaks-debloat-plugins` run
`1797430031301218481` PASS is the pre-narrowing baseline (narrowed VM rerun
pending; disposable overlay). Parked-car manager apply/remove, control API,
helper exact restore and a narrowed two-plugin clean reboot were validated on
2026-12-16; all-seven reboots hung at the logo and full seven-plugin clean-boot
validation remains pending. See `docs/25-package-platform.md` §2.6.1/§7 and
`docs/38-installation-and-migration.md` for installation/migration constraints.
