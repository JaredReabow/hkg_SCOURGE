# Tweaks monolith split migration (TS6, WIP)

**Status: offline/synthetic-tested only. Not car-validated.** This applies to
the composite migration/rollback tool itself; the limited host 0.1.4/core
0.2.4 car evidence does not validate this migration tool. Migrate only a unit
that has the **legacy monolith** installed. Do not use it on a fresh manager
image or as part of the `docs/33` fresh eight-package run; the manager-first
lifecycle and migration decision matrix are in
[`docs/38-installation-and-migration.md`](../../../docs/38-installation-and-migration.md)
§3. Only historical build 5 is car-validated firmware.

This is the composite migration from the legacy Tweaks monolith to:

- `tweaks-core` (8091, `/rw_data/tweaks` writer),
- the `tweaks` host and the five default module packages (`tweaks-night-mode`,
  `tweaks-deep-red`, `tweaks-disclaimer`, `tweaks-auto-dst`,
  `tweaks-ota-block`),
- the independent `reboot` package (8092).

The tool is `packages/tweaks/migration/tweaks_split_migrate.py`. It drives the
real `scourge-pkg` planner/transaction engine and owns the multi-root
snapshot, old QML/daemon retirement, config version, split marker and
rollback.

## What is and is not in the repository

The checked-in fixture is synthetic: paths and hashes are placeholders and no
OEM bytes are present. The real catalog must be generated from the owner's own
installed monolith (or a docs/23 capture) and kept local. The real stock
backup chain and `oem_layout.json` are owner-supplied. The test in
`tools/vm/tests/test_tweaks_split_migration.py` proves the orchestration
against the real manager with synthetic files only.

## Prerequisites

1. Owner's own vehicle, parked and off-road; official firmware
   `NE_E.EUR.S5W_L.001.001.260128`.
2. The legacy monolith installed and its stock/prior-layer backup chain present
   at `/rw_data/tweaks/backup`. The monolith's restore points are
   `backup/latest` (the `HomeScreen/`, `component/` and `AppStandbyClock/`
   files captured before install) and `backup/wrandr.orig` (the vendor
   `wrandr`). Keep the whole `backup/` tree; do not flatten `latest/`.
3. `packages/manager/out/bin/scourge-pkg` built and installed for the target.
4. A real `legacy_catalog.json` generated from the installed monolith
   (**schema 2**): one complete captured set with exact sha256, size and mode
   per managed file. Schema 1 `any_of` lists are rejected by the manager, not
   upgraded.
5. The OEM Home layout capture at `/rw_data/scourge/ui/oem_layout.json`.
   Without it the manager refuses to publish a layout.
6. Split bundles for `tweaks-core`, `tweaks`, the five default modules and
   `reboot`. The tool's `spec.example.json` lists those bundle ids and paths;
   the source tree has no prebuilt signed release bundles. Each split package
   stages `out/usb/payload` (where its build script exists), and the shared
   manager fixture (`packages/common/test_tweaks_platform_plan.py`) assembles
   and validates manifest + payload for offline tests. Signed bundles are
   required for any car release; unsigned/devloop flags are local-only and
   are not car instructions (`docs/38`). Optional WIP packages (`tweaks-dlt`,
   `tweaks-debloat-*`) are not part of the default spec example; the debloat
   set stays potentially unstable and `tweaks-debloat-systemd-tune` is
   **BREAKS UI LOAD — DO NOT USE** (`docs/25` §2.6.1).

## Catalog shape

The manager adoption catalog is installed at
`/rw_data/scourge/legacy_catalog.json` (contract:
`packages/manager/contract/adoption-catalog-v2.schema.json`). See
`legacy_catalog.fixture.json` for the **shape only**: its hashes and sizes are
placeholders, and a catalog built from them is rejected — every file needs the
real sha256, size and mode from the owner's installed monolith. The set's
files must live under the single runtime `inventory_path` (`/rw_data/tweaks`)
and the declared `service` must be the exact unit the set adopts (or empty);
the shared QML, unit and `/usr/bin/wrandr` are handled by the migration
snapshot/retire list, not by the adoption inventory.

## Migration spec

See `spec.example.json`. The placeholder `<sha256 …>` values must be replaced
with the real hashes from the owner's backup chain; preflight refuses a missing
or mismatched hash. Important fields:

- `bundles`: ordered split bundle directories. `required_ids` must be a subset
  of the declared bundle ids, so a missing core/host/Reboot bundle stops the
  run before any write. The split packages are manager WIP; `docs/33` does not
  cover this migration.
- `stock_backup`: the monolith's backup root `/rw_data/tweaks/backup`. A
  `restore` value is relative to that root: `latest/HomeScreen/...`,
  `latest/component/...`, `latest/AppStandbyClock/...` and `wrandr.orig`.
- `retire`: files to restore from `stock_backup` or remove. Shared HomeScreen
  QML is restored; old Tweaks/Reboot pages, tiles, switches, the picker, the
  `/app/share/AppHomeScreen/tweaks` assets and the old unit are removed.
  AppStandbyClock entries are `optional` because a given unit may not have
  every theme base.
- `required_ids`: package ids that must be present among `bundles`.
- `marker`: `/rw_data/tweaks/.scourge-split-v1`.
- `config`: core config path; migrated to version 3 with all other lines kept.
- `legacy_service`: `tweaks-daemon.service`.

Every `restore` entry must carry the owner's `sha256`. The migration rechecks
the hash at retire time as well as in preflight; a modified stock backup is a
stop, never a best-effort restore.

## Commands

```sh
# Dry run: verify catalog/inventory, stock backup, OEM layout, bundles.
python3 packages/tweaks/migration/tweaks_split_migrate.py \
  --spec /path/to/migration.json --json

# Apply. Parked vehicle, owner approval.
python3 packages/tweaks/migration/tweaks_split_migrate.py \
  --spec /path/to/migration.json --approve --json

# Restore the monolith snapshot.
python3 packages/tweaks/migration/tweaks_split_migrate.py \
  --spec /path/to/migration.json --rollback --json
```

The tool prints each bundle's `plan_id` and the split marker. The runbook must
capture those IDs in the owner's record. The manager binary is found through
`SCOURGE_MANAGER_BIN`/`--manager` or `packages/manager/out/bin/scourge-pkg`
(build it with `packages/manager/scripts/build.sh` first).

## Safety and limits

- The migration is parked-gated through the manager's adoption/apply gates.
- A split marker blocks the legacy installer and restore scripts. Older
  already-built restore media cannot be assumed to honor it; do not reuse
  them after the split.
- The legacy restore removes `config.conf`; the split marker guard is what
  prevents that path. The migration snapshot restores the pre-split config on
  rollback.
- A missing or modified managed file, stock backup, adoption snapshot or OEM
  layout stops the migration. Never bypass a hash gate.
- Rollback restores files, config, QML, unit and the legacy service. A failed
  rollback writes `rollback-incomplete` and must be reported as incomplete,
  never success. Snapshot and restore preserve extended attributes where the
  filesystem permits; a target whose SMACK labels cannot be preserved still
  needs the documented relabel step.
- The marker is written before the final verification. If verification fails,
  leave the marker in place and use `--rollback`; do not delete the marker by
  hand.
- If the Home screen is full, the manager places overflow tiles in All Apps;
  the migration accepts exactly one Tweaks and one Reboot tile across both
  surfaces. Do not force a full Home screen into a different layout.
- Reboot remains independent: removing the Tweaks packages must leave its
  receipt/page/daemon intact, and vice versa.

## Validation status

- Synthetic manager test: preflight (including missing catalog/stock/OEM
  layout/bundle and modified stock backup), adoption snapshot, split install,
  full QML retirement, config v3, registry/layout, marker and marker guard;
  a per-unit fake systemctl proves the old writer is disabled/stopped,
  `verify()` rejects an active writer, rollback restores its enabled/active
  state, and Reboot independence holds after either package set is removed.
- Real hashes, real stock backup and OEM layout: **not present in the repo**.
- Vendor Qt 5.4, VM and car execution: **pending**. No car validation claim.
