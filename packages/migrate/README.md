# migrate — QUARANTINED historical legacy WiFi-removal tool

**Status: HISTORICAL / UNSUPPORTED — DO NOT BUILD, COPY, DISTRIBUTE OR RUN ON
A VEHICLE.** This directory is not a schema-2 manager package and is not a
supported migration path. Its script can continue to destructive steps after
unverified preconditions. The manager-first lifecycle and migration decision
matrix are in
[`docs/38-installation-and-migration.md`](../../docs/38-installation-and-migration.md)
§3.1.

## Why quarantined (current script behavior; not gates)

`scripts/run_stuff_migrate.sh` does **not** fail closed:

- **Failed/unverified radio Off:** it calls each legacy daemon with
  `--mode off`, but if the result or status file does not show `mode=off` and
  `wlan_on=false`, it logs a warning, forces `wlan0` down (`radio_forced=1`)
  and continues. A forced interface-down is not independently verified
  radio-off. **STOP** whenever either radio has not been verified off; do not
  authorize or continue any migration.
- **Missing transaction ledger:**
  `/rw_data/wifi/backup/latest/transaction/files` is used to restore
  pre-existing owner files and accounts. If that ledger is missing or
  unreadable, the script logs a warning and continues toward removing the
  known WiFi unit and other destructive steps. That is not ownership or
  rollback evidence. **STOP** whenever the ledger or any required evidence is
  missing, incomplete or unverifiable.
- Other warning paths also continue rather than stopping at the first
  unverified precondition. Passing manifest checks or offline fake-root tests
  does not establish safety and is not permission to run it.

No build, staging, apply or migration invocation is provided. The historical
builder (`scripts/build_payload.sh`) and packager (`scripts/package_release.py`)
are mothballed and refuse to produce new packaging. Historical build-time
inputs (audit record only, not a procedure) were an owner-supplied
`SCOURGE_ROOTFS` with the extracted matching 260128 vendor rootfs/glibc/PCL
for Tweaks and `SCOURGE_DROPBEAR` for a static `dropbearmulti` for Wifi1b.
Historical outputs under `packages/migrate/out/` are not deployment media and
must not be used.

Preserve and report evidence instead of improvising: keep `/rw_data/wifi`,
`/rw_data/wifi1b`, backups, logs and any marker intact; do not force interfaces
down or delete files by hand.

## Preserved restore behavior (reference only)

The migration was one-way. `scripts/run_stuff_restore_migrate.sh` (shipped
as `run_stuff_restore.sh`) is intentionally a no-op: it reports whether the
`/rw_data/wifi1b/migration.done` marker exists and does not restore old WiFi.
To put WiFi back after a historical migration, use the original WiFi-bearing
bundle and install WiFi before Wifi1b; there is no old-WiFi restore path.
Never reuse an old migration stick after a schema-2 `wifi` marker exists
(`/rw_data/wifi/.scourge-wifi-package`).

If a historical `backup/wifi-pre-migration-*` archive exists on a stick, treat
it as private: it can contain WiFi configuration and credentials. Keep restore
scripts, markers and backups intact. The historical runner and restore scripts
are unchanged for audit; only new packaging is disabled (builder/packager
refuse).

## Historical tests

`tests/test_migrate.py` and its fake-root fixtures remain in the tree for
audit of the historical script. They do not make the tool safe or supported
and must not be used as a reason to run it.
