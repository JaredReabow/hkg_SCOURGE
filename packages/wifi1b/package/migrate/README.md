# Wifi1b → wifi migration driver

**Status: WIP legacy driver; offline/fake-root-tested only, not car-validated.**
It is not a manager package install instruction. See the manager-first
lifecycle and migration decision matrix in
[`docs/38-installation-and-migration.md`](../../../../docs/38-installation-and-migration.md)
§3 and `docs/25` §5.

The driver implements the docs/25 §5 chain for a unit that still has Wifi1b
and no old WiFi:

1. Refuse (STOP) if old WiFi is present/active, `/rw_data/wifi` or
   `wifi-daemon.service` already exists, a `wifi` account exists, or the
   Wifi1b state is incomplete. If old WiFi is present, **STOP and preserve
   state**: the historical `packages/migrate` flow is quarantined
   (`docs/38` §3.1) and must not be built or run; there is no supported
   old-WiFi removal path, and old WiFi is never restored.
2. Verify every managed Wifi1b file against the captured inventory
   (`scripts/generate_inventory.py`), including exact modes and account lines.
   Unresolved `__PRIOR_*__` placeholders are a block, not a wildcard.
3. Require the Wifi1b shared-QML transaction ledger (or an explicit
   `--shared-qml-base`), so the additive Wifi1b patch is retired from the
   shared HomeScreen files without a package QML write.
4. Snapshot managed files, owner data, accounts, units, drop-ins and QML under
   `/rw_data/.scourge-wifi-migration/<stamp>/`; write a journal.
5. Stop/disable Wifi1b, verify the radio reports off, move owner data, rename
   the account/unit, install the final `wifi` payload and adapter QML, rebuild
   the legacy registry bridge, and write
   `/rw_data/wifi/.scourge-wifi-package`.
6. Rollback restores Wifi1b from the snapshot. There is no old-WiFi restore
   path.

Test-only options (`--root`, `--systemctl`, `--skip-radio-check`,
`--no-restart`) exist only for the fake-root suite in `../tests/test_migrate.py`.
Real car runs require `--approve` and the default systemctl/radio checks.

The marker is a guard for updated historical migrate sticks; already-built
quarantined sticks cannot be assumed to check it. Do not reuse an older
migrate stick after the marker exists.

The legacy driver preserves the Wifi1b unit's prior enabled/active state on the
new `wifi-daemon.service` so a car that was working before the rename keeps
running. The schema-2 manifest separately declares `enable: false` and
`start: try`; the manager path owns that activation policy through the
`wifi-namespace-migrate@1` composite and `runtime_control` (offline-tested,
car-pending). The WIP legacy driver remains the only executable path for a
Wifi1b-only legacy install (old WiFi absent) because A1 adoption does not
cover its host QML, drop-ins and accounts
(`packages/wifi1b/package/README.md`). If old WiFi is present, STOP and
preserve state (`docs/38` §3.1).
