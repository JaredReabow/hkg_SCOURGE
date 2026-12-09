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
- `tests/` — manifest shape, signed bundle, and Qt offscreen adapter tests.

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

The integrated Phase 1B model/planner is main `9c2bc34`. The generated
fresh-install manifest uses its strict shapes:

- `relations.requires` is `[{name, version:int}]`; `conflicts` is
  `[{name, version:int, severity}]`; `ui` has only `tiles`.
- `vendor-copy` is exactly `{kind, source, destination, sha256, mode}`. Phase
  1B permits package-scope vendor-copy when the destination is package-owned.
- The **fresh-install** manifest omits `adopt`; Phase 1B still refuses
  adoption. The rich Phase 4 inventory stays in `adopt_inventory.json` and is
  not a planner input.
- `validation.facets` are `{name, level, note}` objects; levels are
  `unvalidated`, `offline-validated`, `vm-validated`, `car-validated`, `wip`.
- `files[].prior` is emitted as an object (`absent` here; `any_of` for known
  package upgrades).
- `payload` entries are `{path, sha256, size}` and files reference `path`.

**Phase 1B plan evidence:** main `9c2bc34` parses the fresh manifest and plans
it successfully with the package-scope vendor copy. A local plan against a
disposable filesystem root containing the pinned 260128 `/usr/bin/dbus-send`
produces:

```text
plan_id: plan-1ee10c7cfdc00b66
consent_fp: f389c766d1135a5041d9dc3289752f03802a40b9e6741327219fcb2da25e15af
```

This was an unsigned local bundle, so the plan carries the platform `Unsigned
bundle` hard/H1 warning; it is not an install or a car claim. `manager_min` is
`0.7.0` to match the Phase 1B manager. The package remains offline-validated
only.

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
```

The Qt test is host Qt 6 offscreen, not the vendor Qt 5.4 runtime. The existing
Battery daemon/stats tests remain in `packages/battery/tests/`; no car claim is
made.
