# Package-platform VM scenarios (proposed)

TARGET: Ioniq 5 Gen5W_L, firmware `NE_E.EUR.S5W_L.001.001.260128` (EU).
Companion to `docs/25-package-platform.md`. These scenarios are **not yet
implemented** in `tools/vm`; the host-side tests they complement live under
`packages/manager/tests/` and `packages/*/tests/`.

## Mode V — vendor kernel

### `package-manager-install`

Fixture: a disposable overlay of the owner's V0.7 rootfs, or a build-5 rootfs
with the V0.7 overlay appended.

Checks:

1. `scourge-pkg list` shows the image-baked `sigfree` entry.
2. Install a tiny signed file package from a guest-local bundle; receipt and
   file hash are present; a second apply is a no-op.
3. Reboot the same disk; the installed state still verifies.
4. Remove the package; the original file is restored byte-for-byte, mode,
   owner, and SMACK xattr included.
5. `scourge-pkg recover` on a clean state reports nothing to do.

### `sigfree-drift`

1. On a build-5/V0.7 fixture, verify both facets (`ok`, or `ok-anchors` when
   the gate table is unprovisioned).
2. Revert one updater stub in a disposable overlay; `verify` reports `stock`.
3. Reboot; the boot guard re-applies the stub; `verify` is clean.
4. Make the binary size wrong; the manager refuses with an actionable error
   and changes nothing.
5. Run the SMACK probe; record `bringup-switch`, `onlycap`, flag presence,
   `chsmack` and `setfattr` results. This measures gate 6 in the VM; the car
   measurement remains separate.

### `package-recovery`

1. Use a named checkpoint to kill QEMU between the first file rename and the
   second in a two-file transaction.
2. Boot the same disk; `recover` rolls the first file back or completes the
   transaction; the mixed state must never be reported as installed.
3. Repeat at the journal fsync boundary and with a full `/rw_data` (ENOSPC).
4. A full `/rw_data` refuses the apply before any write and names the required
   bytes.

### `package-micom-policy`

Fake MICOM backend, no vehicle bus.

1. Permissioned: an undeclared package, wrong token, missing `park` state, and
   an argument over the schema are all denied and audited.
2. A declared operation is allowed and audited.
3. Root mode lifts grants but still rejects unknown operations, bad arguments,
   and missing required state.
4. A direct backend call by a restricted client is attempted; record whether
   the platform actually prevents it. Do not claim a sandbox if it does not.

### `package-log-caps`

1. Flood `scourge-logd` above the per-source and total caps.
2. Assert active and rotated sizes, dropped-record notice, and that the
   transaction receipt survives.
3. Confirm no output goes to a public listener.

### `package-ssh-detach`

1. Start a Wifi1b-style upgrade through `systemd-run`/the manager job path.
2. Kill the SSH client and the SSH listener during the job.
3. The local job completes or rolls back; the durable receipt is readable
   after reconnect (or over USB).
4. Repeat with a failed candidate service; the old service is restored.

## Mode C — compat kernel / Qt

### `scourge-ui`

1. Render the SCOURGE tile on a full OEM grid; the tile hits its page slot and
   opens the page.
2. Switch tabs; verify the package list, log tail, terminal gate, and settings
   controls are reachable.
3. Open the terminal only after the hold confirmation; close it on foreground
   loss and on the Back/Home path. The terminal must not accept input behind
   another app.
4. On-screen keyboard/keys send the expected bytes; a long-running command
   can be interrupted with Ctrl-C.
5. Root-mode banner and the persistent setting survive a simulated reboot.
6. Remove the last tile in a fixture and confirm the page clamps rather than
   showing a blank page.

## Harness alterations

- **Earlier-build fixture**: a disposable overlay that reverts selected stubs
  and the SMACK anchors; never modify the base image.
- **Named crash checkpoints**: a test-only environment hook in the manager
  transaction loop (e.g. `SCOURGE_TEST_CRASH_AT=file-rename:2`) that exits
  after a journal write. Production builds ignore it.
- **Fake MICOM backend**: a small guest script that records calls; no real
  `dbus-send` and no vehicle bus.
- **Isolated SSH lane**: a guest-local SSH fixture where the client/listener
  can be killed; physical WLAN/USB behavior is still a car check.
- **SMACK probe assertions**: Mode V only; Mode C SMACK is approximate.
- **OEM-model fixture**: vary page occupancy without changing item count, so
  the layout revision path is exercised.
- **Metadata assertions**: mode, owner, `security.SMACK64*` on restore.
- **Failure bundles**: capture the transaction journal, plan, receipt, and
  path/hash diff; never copy owner credentials or log bodies.

Add scenarios as `tools/vm/scenarios/<name>.json` once their checks exist in
the harness; until then this document is the reviewable plan, not a claim that
the scenarios run.

## 2026-11-23 execution results

The V0.7 rootfs was built from the owner-supplied official 260128 EU package
and booted in this checkout:

| Check | Run | Result |
|---|---|---|
| Mode V vendor-kernel boot, final V0.7 rootfs | `1795451026085345352` | PASS |
| Mode C compat-kernel boot, final Unsigned V0.3 rootfs | `1795451032733192162` | PASS |
| Mode V `sigfree` list/verify + SMACK probe | `1795451040640903591` | PASS |
| Mode C `ui-smoke` visible frame, final V0.7 rootfs | `1795451051962236629` | PASS |
| Mode V boot, final Unsigned V0.3 rootfs | `1795451029419111542` | PASS |
| Mode C compat-kernel boot, final V0.7 rootfs | `1795451077921045961` | PASS |
| Unsigned daemon binaries/units present | `1795451033933622822` | PASS |
| VM harness unit suite | `pytest tools/vm/tests` | 519 passed, 92 skipped |

`sigfree verify` reported `ok` for AppLauncher, AppUpgrade, AppScomoDM,
AppDMClient, `/etc/smack_setup.sh`, and `/etc/smack_permissive`. The SMACK
probe's `chsmack` and `setfattr` checks succeeded. `bringup-switch` read 0 in
the research init because vendor `smack_setup.sh` does not run there; that is
not a car measurement and gate 6 remains open.

The SCOURGE page/tile rendered successfully in a Qt 6 offscreen runtime
(`packages/scourge-ui/out/qt/*.png`). The vendor Qt 5 `qmlscene` attempts
failed to create an EGL context with the stock rootfs Mesa; the lab's
`update-graphics` scenario already documents this as expected-fail
(`qt-shutdown-hang`). A stock-Qt5 page screenshot is therefore not claimed.

`out/usb.img` was not built: the builder has no passwordless sudo/loop. The
TE2 rootfs, wrapper and both normal-USB packages were built and preflighted.

## 2026-12-09 host-fixture execution (Phase 6, WIP)

`tools/vm/tests/test_package_manager.py` now drives the real manager CLI and
loopback API against disposable `/tmp` fixtures and synthetic schema-2
bundles. The fixture builder in `tools/vm/harness/package_manager.py` contains
no OEM material; the manager binaries are built separately and the tests skip
with the build instruction when they are absent.

| Case | Host-fixture status |
|---|---|
| signed and unsigned install, receipt/hash, remove restores bytes/mode | implemented |
| repeat plan is a no-op | implemented |
| repeat apply followed by remove | implemented: manager `a41ac62` preserves the installed receipt across a no-op apply, so remove restores the prior bytes/mode |
| Park gate for driving/unknown/malformed/stale/missing on apply, detached jobs and `POST /jobs` | implemented (`not parked` / HTTP 403 `not_parked`) |
| stale plan (`409 stale_plan`) and missing warning token, no writes | implemented for `POST /jobs`, `POST /apply` and CLI apply |
| service `start: try` failure keeps files and records a Soft warning | implemented with a stateful fake `systemctl` |
| service `start: require` failure rolls back files and prior enabled/active state | implemented with a stateful fake `systemctl` |
| duplicate tile id across installed packages | implemented (planner refuses before writes) |
| exact legacy adoption dry-run/approve, snapshot, removal restore, unknown-file refusal | implemented against a synthetic catalog/inventory; no real firmware hashes are shipped |
| adoption of an active legacy service | implemented: dry-run reports it active, approve stops and records `legacy_service_active`, removal restores it |
| adoption snapshot loss or tamper | implemented: removal fails closed, keeps the adopted receipt and leaves managed bytes unchanged |
| replaces / removal restore | implemented: a replacement retires the old layer, removing it restores the old receipt, bytes and mode, and removing the old package restores the stock layer |
| forward/reverse install order receipt projection | implemented for receipt metadata and sorted list; placement is not asserted |
| HomeScreen placement sort and remove-middle compaction | implemented: manager sorts `(order, package, tile_id)`, fills the first free OEM cell and compacts after removal |
| corrupt layout-registry recovery | implemented: `scourge-pkg layout --rebuild` republishes a coherent registry generation and bumps the revision |
| layout overflow with `all_apps=false` | implemented: plan and apply refuse before writes, and `layout` refuses to publish an overflowing document |
| `ui.contributions@1` registry output | implemented: canonical sorted single-control descriptors for `tweaks` and `network`, with `state_revision`; rebuild clears entries after uninstall |
| contribution/layout API | implemented: `/ui/contributions`, `/layout/rev`, `/layout/tiles` and `/layout/rebuild`, including revision headers |
| recovery/pending fail-closed | implemented: a missing rollback backup refuses recovery, keeps the pending marker, reports degraded health and blocks another mutation; a valid intent rolls back |
| 1280x720 advanced/all-apps adapter contract | implemented by running the existing `packages/ui-adapter-spike/tests/test_adapter.sh` gate when Qt 6 `qmltestrunner` is available; not a manager registry test |
| All Apps no-space fallback | implemented in both the manager layout (overflow listed in `all_apps`) and the adapter gate (blocked or routed) |

These are host fixtures, not VM boots and not car/OEM validation. The current
host suite has 23 package-manager cases and stays green against the real
manager binary; a guest scenario JSON is intentionally not added until the
manager and layout probe can run in a guest without OEM fixtures, because
adding one now would advertise a scenario the harness could not execute.
