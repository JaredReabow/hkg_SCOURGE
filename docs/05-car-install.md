# 05 — The car run (TOCTOU deployment)

TARGET: Ioniq 5 Gen5W_L (Linux), firmware 260128 (EU). Read docs/12 first.

**Supported path and stop warning:** this runbook is only for the exact
historical build 5 matching the [docs/03](03-stage1-build.md) table. Do not
substitute current-tree build 6 (all-locale `config/messages.json`), TOCTOU
V0.7 or Unsigned V0.3 into this supported flow. A real ELF/hash/pin/gate
mismatch stops (verified `.ver` package-map variant warning excepted —
[AGENTS rule 4](../AGENTS.md)); offline `VERIFY: OK`/`PREFLIGHT: OK` is not car
validation, manual acceptance or recovery proof. Full release/validation rules:
[docs/03](03-stage1-build.md) and [AGENTS.md](../AGENTS.md). A controlled WIP
validation run is separate and stays WIP (recorded hashes/table, owner
approval, recovery plan, parked/off-road).

## Preconditions

- **Your own vehicle.** Parked, off-road, battery supported for a 1–1.5 h
  update. Nothing in this repo should ever touch a vehicle in service.
- **Owner go/no-go for this car (manual parked-car gate):** the owner has
  reviewed the exact historical build-5 artifacts, the `docs/03` hash table,
  the complete preflight output, the WIP/validation status and the recovery
  plan, and has explicitly accepted proceeding on this parked car. A green
  preflight alone is not acceptance. This is permission to run on this parked
  car, not release acceptance; for a WIP/new build, keep the separate release
  gate in docs/03 after controlled validation.
- The stage-1 build passed `09_preflight.sh` and every artifact matched the
  historical build-5 known-good table (docs/03). The current tree's builder
  defaults to WIP build 6 and cannot reproduce that table; do not use a
  current-tree build here.
- The rig is deployed and armed (docs/04), watchdog disabled, `toctou.log`
  tailing.
- A recovery plan exists and is owner-approved. The unit has two rootfs slots
  (`p3`/`p5`) and the update writes the inactive slot, but **automatic A/B
  fallback or recovery after a failed/interrupted install is not established**.
  Do not rely on it or assume the active slot/unit is safe. Keep a stock
  260128 package and the rig available as a recovery attempt, not a guarantee.

## The run

1. Power the Pi independently; connect its **data** port to the head
   unit's USB data port.
2. On the head unit: `Settings > General > Software Update > Update via
   USB`. Confirm the same-version reinstall prompt (version stays
   `NE_E.EUR.S5W_L.001.001.260128`).
3. Watch `toctou.log`:
   - `PASS #1 ... served=GENUINE` (the md5/RSA check reads the genuine
     container)
   - `*** SWITCH at pass #2 ***`
   - `PASS #2 ... served=EVIL` (the install reads the modified container)
4. Let the update finish completely. **Do not unplug the Pi, do not power
   off, do not interrupt.** The head unit reboots into the new rootfs.

## Post-boot verification

- The startup safety-disclaimer screen shows the boot message. Historical
  build 5 patches only `en-gb`/`en-au` with the old text ("Good news
  everyone!..."); the other 24 locales keep the OEM disclaimer. The optional
  all-language SSH refresh (docs/08) is WIP/offline-tested and not car-proven;
  build 6 uses all 26 locales and is WIP.
- Plug a FAT/exFAT stick with `payload/run_stuff.sample.sh` (renamed to
  `run_stuff.sh`) at its root: within ~8 s the failsafe runs it as root and
  writes `RUN_STUFF_OK.txt` back to the stick (uid=0 proves the root
  channel).
- `/rw_data/initial_root.log` shows the loader start and the run.
- The updater stubs are in place: the sample's `updater_guard` line, or
  `scripts/15_car_preflight.sh` from an update drive, reports bytes at seven
  offsets (five in AppUpgrade: four SCOMO + FUMO; two in AppScomoDM).
  `15_car_preflight.sh` is a diagnostic report script: it writes its report
  under `/rw_data` and the stick, does not change system binaries, always
  exits 0, and does not check AppDMClient, AppLauncher, SMACK or recovery.
  Inspect the report manually; it is not a pass/fail release gate.

## Failure handling

| Symptom | Meaning / next step |
|---|---|
| No `PASS #1` in the log | The head unit did not read from the gadget — check the cable (data, not charge-only), the UDC bind, and that the update was started from USB. |
| `PASS #1` but no switch | The update never reached the install read; re-arm and retry. Do not power off mid-update. |
| Update fails mid-install | Stop and preserve evidence. Do not assume the inactive slot or automatic A/B fallback recovers; no such fallback has been demonstrated. Follow the owner-approved recovery plan (stock package + rig) only after diagnosing. |
| Boot message unchanged | The displayed `.qm` may be the copy inside `new_gui.tar.gz` (a separate partition copy); that variant is intentionally not part of the initial build. |
| Failsafe does not run the stick | Check the stick is FAT/exFAT at the root, `run_stuff.sh` at the root, and `/rw_data/initial_root.log`. |

## After a successful run

- The car is now rooted with the failsafe (docs/06) and the stubbed
  updater (docs/08).
- Install or migrate packages starting with
  [docs/38-installation-and-migration.md](38-installation-and-migration.md)
  (legacy build-5 route: `packages/compose.sh`, docs/07). Experimental AltUI
  is documented in [docs/39-altui.md](39-altui.md).
- If you no longer want the rig connected, tear it down on the Pi
  (`99_teardown.sh`); it is not needed after the first flash.
- Keep the rig and a stock package for a recovery attempt (not a guarantee).

## Evidence worth keeping

Photos of the update screen at each stage, `toctou.log`, the stick's
`RUN_STUFF_OK.txt`, and `/rw_data/initial_root.log` — they are the record
that the deployment matched the documented flow.
