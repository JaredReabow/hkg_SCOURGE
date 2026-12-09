# Battery package — schema-2 platform definition

Status: **WIP / offline-only**. No package-manager path is car-validated.
The maintained Battery app source is `4ca7f8e`; the legacy USB installer and
its shared HomeScreen patch are untouched.

This directory is the package-platform lane, not a replacement for the legacy
installer. It defines:

- `manifest.template.json` — the schema-2 template. `build_bundle.py` fills
  every payload hash/size at build time; there are no shipping hash literals.
- `component/scourge-packages/battery/Tile.qml` and
  `HomeScreen/scourge-packages/battery/Page.qml` — adapter-path UI. The page is
  the current Battery page moved under the adapter contract; it does not patch
  shared HomeScreen QML.
- `systemd/battery-daemon.service` — the package-owned unit. It starts the
  daemon from `/app/share/scourge/packages/battery/bin/` and uses the vendor
  CANService copy at `/rw_data/battery/bin/CANService`. The legacy unit is
  adoption prior only.
- `vendor_pins.json` — the 260128 `/usr/bin/dbus-send` pin. Vendor bytes are
  never committed or bundled.
- `legacy_priors.json` / `adopt_inventory.json` — known legacy variants for the
  Phase 4 adoption catalog. The manifest itself carries only the Phase 1A
  single `{legacy_id, inventory_path}` descriptor.
- `legacy_assets.json` / `legacy_assets.py` — owner-provided legacy asset
  intake (see below).
- `tests/` — manifest shape, signed bundle, Qt offscreen adapter tests, plus
  the legacy asset intake and historical payload rebuild gates.

## Legacy asset intake (owner-provided, no car, no SSH)

`legacy_assets.json` is the intake contract for the legacy Battery payload;
`legacy_assets.py` is the tool. Every asset is a local file the owner names
with an environment variable — the tool has no network, SSH or car path, and
writes only one report into a caller-supplied directory outside the repository.

```sh
# structural check only; reads no asset
python3 packages/battery/package/legacy_assets.py validate

# verify what you supply (the released daemon is required)
BATTERY_LEGACY_DAEMON=/path/to/battery_daemon \
    python3 packages/battery/package/legacy_assets.py check

# write one metadata report into a local directory
BATTERY_LEGACY_DAEMON=/path/to/battery_daemon \
    python3 packages/battery/package/legacy_assets.py record --out /tmp/battery-intake
```

Optional variables follow the same contract: `BATTERY_LEGACY_PAGE_QML`,
`BATTERY_LEGACY_TILE_QML`, `BATTERY_LEGACY_SWITCH_QML`,
`BATTERY_LEGACY_ADVANCED_QML`, `BATTERY_LEGACY_ICON_N`,
`BATTERY_LEGACY_ICON_D`, `BATTERY_LEGACY_UNIT`,
`BATTERY_LEGACY_CAN_SERVICE`, `BATTERY_LEGACY_MICOM_SEND`,
`BATTERY_LEGACY_DBUS_MONITOR`, `BATTERY_LEGACY_INSTALLER_MANIFEST`. A supplied
asset must match the recorded `sha256`/`size`/`mode` exactly; a missing
required asset or any mismatch stops the intake and leaves no report.

The released daemon (`b16ad049…0082b0b`, 1,165,576 bytes, mode `0755`) is
never committed. `capture_status` separates what is actually held:
`owner-provided` (that daemon), `installer-prior` (exact first-party installer
artifact), `vendor-pin` (the unit's own `dbus-send` pin), `capture-pending`
(nothing captured yet) and `lab-only` evidence (`f1698951…` prefix, `d8aeac…`
in-tree build). S1/S2 stay `capture-pending`: `--require-production` fails
until a captured installer payload pins one, and no set is derived by
cross-producting known hashes. `tests/test_legacy_payload.py` rebuilds the
`fec2db0`/`4ca7f8e` artifacts from git into a disposable directory and proves
the released daemon is not reproducible from tracked source.

## Build

```sh
# manifest only (recomputes every payload hash/size; no signature)
python3 packages/battery/package/generate_manifest.py \
    --out /tmp/battery-manifest

# signed bundle (owner key; never commit the seed)
SCOURGE_SIGNING_KEY=<64-hex seed> SCOURGE_KEY_ID=<key id> \
    python3 packages/battery/package/build_bundle.py \
    --out /tmp/battery.scpkg

# local test bundle only
python3 packages/battery/package/build_bundle.py --unsigned \
    --out /tmp/battery-unsigned.scpkg
```

`--binary /tmp/stub --no-build` is the test/fixture path; a real build runs
`make -C packages/battery/src` and enforces a static ELF.

The generated `manifest.json` is build output, not committed; write it to a
bundle/out directory (or `/tmp`). `manifest.template.json` plus the builder are
authoritative; rerun `generate_manifest.py` after Battery source/QML changes and
refresh `adopt_inventory.json` for the Phase 4 catalog.

## Model compatibility (Phase 1A)

The integrated Phase 1B model/planner is main `1263a56`. The generated
fresh-install manifest uses its strict shapes:

- `relations.requires` is `[{name, version:int}]`; `conflicts` is
  `[{name, version:int, severity}]`; `ui` has only `tiles`.
- `vendor-copy` is exactly `{kind, source, destination, sha256, mode}`. Phase
  1B permits package-scope vendor-copy when the destination is package-owned.
- The **fresh-install** manifest omits `adopt`; the planner still refuses a
  manifest adoption descriptor. Legacy adoption is a separate
  `scourge-pkg adopt` catalog operation (see below), and the rich Phase 4
  inventory stays in `adopt_inventory.json`.
- `validation.facets` are `{name, level, note}` objects; levels are
  `unvalidated`, `offline-validated`, `vm-validated`, `car-validated`, `wip`.
- `files[].prior` is emitted as an object (`absent` here; `any_of` for known
  package upgrades).
- `payload` entries are `{path, sha256, size}` and files reference `path`.

**Phase 1B plan evidence:** main `1263a56` parses the fresh manifest and plans
it successfully with the package-scope vendor copy. A local plan against a
disposable filesystem root containing the pinned 260128 `/usr/bin/dbus-send`
produces:

```text
plan_id: plan-abe5b142a24e5f3a
consent_fp: 37aef1327d136382184825f353c848c07ec01f1d9518b5fcbb50a82533f982a9
```

This was an unsigned local bundle, so the plan carries the platform `Unsigned
bundle` hard/H1 warning; it is not an install or a car claim.

The disposable apply/remove fixture (fake systemctl) completes an apply followed
by remove, with the unit enabled/started and then disabled/stopped, owner data
preserved, and all package files removed. Run against the real vendor pin, the
apply plan is `plan-abe5b142a24e5f3a` and the remove plan is
`plan-7c9825c0942b0079`; the synthetic-vendor CI run is
`plan-5bc5eeb518c21cf2` / remove `plan-15ede7ed8a680fd9`. A second fixture
forces `systemctl enable` to fail and verifies the transaction rolls back every
package file. See `tests/test_apply_fixture.py`.

`manager_min` is `0.7.0` to match the Phase 1B manager. The package remains
offline-validated only.

## Unit and data

- `battery-daemon.service` is package-owned and points at the package daemon
  path. The legacy unit is a prior/adoption artifact, not the managed unit.
- The manager must stop/disable a legacy `battery-daemon.service` before
  installing, capture its prior enabled/active state, and restore that state on
  rollback. The model's service entry requests `enable: true`, `start: "try"`;
  prior-state handling is a planner/transaction requirement.
- This fresh-install manifest uses `prior: absent` for the unit. Installing
  over a legacy battery requires the Phase 4 adoption/upgrade path (an
  `installed` receipt prior or an adoption-specific prior set); do not paper
  over it by weakening the fresh-install prior.
- `/rw_data/battery` is owner data: `purge_on_remove: false`. The daemon writes
  `status.json`, `daemon.log` and `stats/` there. Do not delete owner files.
- `/rw_data/battery/bin/CANService` is the vendor-copy destination and is
  hash-pinned; it is not a payload member.
- The exact released legacy daemon prior is
  `b16ad049…0082b0b` / `1165576` bytes; the in-tree build pin is provisional.
  `legacy_catalog.example.json` is the machine-readable adoption catalog for
  the `/rw_data/battery` runtime inventory. The manager's single-root inventory
  cannot adopt the legacy QML/unit at `/app` and `/etc` in one receipt; their
  exact hashes stay in `legacy_priors.json` for the adapter/migration lane.
  `tests/test_adopt_fixture.py` exercises the exact b16a daemon, service
  stop/restore and adopted-receipt removal when given the owner-provided binary.

## Refresh after the Battery App branch lands

1. Rebuild `packages/battery/src/battery_daemon` from the settled source.
2. Run `python3 packages/battery/package/refresh_legacy_priors.py` (optionally
   `--include-daemon` only for a build-local provisional entry). Never remove
   old variant hashes.
3. Re-run `generate_manifest.py`; inspect the new payload hashes and refresh the
   adapter Page/Tile imports if the Battery App changed its QML model surface.
4. Re-run `tests/run_all.sh` and the manager parser check.

## Tests

```sh
python3 packages/battery/package/tests/test_manifest.py -v
python3 packages/battery/package/tests/test_bundle.py -v
python3 packages/battery/package/tests/test_adapter_qt.py

# real manager transaction fixture (disposable FS root, fake systemctl)
SCOURGE_PKG_BIN=<built scourge-pkg> \
SCOURGE_GATES=<update_gates.json> \
    python3 packages/battery/package/tests/test_apply_fixture.py

# exact legacy adoption fixture (owner-provided released daemon)
SCOURGE_PKG_BIN=<built scourge-pkg> \
BATTERY_LEGACY_DAEMON=<released legacy battery_daemon> \
BATTERY_VENDOR_SOURCE=<vendor dbus-send> \
    python3 packages/battery/package/tests/test_adopt_fixture.py
```

`run_all.sh` runs the first three and skips the fixtures when their manager or
owner-provided inputs are absent. The Qt test is host Qt 6 offscreen, not the
vendor Qt 5.4 runtime. The existing Battery daemon/stats tests remain in
`packages/battery/tests/`; no car claim is made.
