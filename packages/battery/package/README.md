# Battery package — schema-2 platform definition

Status: **WIP; the manager package path is not generally car-validated and
Battery 2.0.0 has only a 2026-12-16 WIP deployment smoke on the owner's car
(basic status/feed checks); formal car validation is pending.** Battery 2.0.0
consumes the `power-telemetry` feed and declares
`requires: scourge.power-telemetry@1`; the only car-validated battery
behaviour is the 2026-12-08 preheat run in READY/gear 5 (Park and opt-in
countdown not validated). Battery 1.0.2 is offline/VM-only and was not
deployed or car-validated; 2.0.0 has only a 2026-12-16 WIP deployment smoke
(basic status/feed checks). The 2026-12-22 fresh-telemetry
Start/health gate is vcan/host/package-test validated only. The legacy USB
installer builds and stages both daemons (WIP until car-validated; the route
is deprecated for new installs — see `docs/38-installation-and-migration.md`);
the shared HomeScreen patch is untouched. The legacy installer refuses a
manager-owned unit, requires fresh payload-matched daemon processes and a
successful UI relaunch, and fails on systemctl/UI failures; its restore
reports `services=FAIL` and preserved manager units as a conflict.

This directory is the package-platform lane, not a replacement for the legacy
installer. It defines:

- `manifest.template.json` — the schema-2 template. `build_bundle.py` fills
  every payload hash/size at build time; there are no shipping hash literals.
- `component/scourge-packages/battery/Tile.qml` and
  `HomeScreen/scourge-packages/battery/Page.qml` — adapter-path UI. The
  manifest tile opts in with `allow_driving: true` and the page declares
  `drivingPolicy: "allow"`, so the adapter opens it in motion without a
  dialog; the page property is never honoured without the manifest opt-in. The page is
  the current Battery page moved under the adapter contract; it does not patch
  shared HomeScreen QML. The page carries its own day/night palette
  (`HomeThemeHelper` roles plus the SCOURGE surface pair) and the preheat-band
  layout described in `../SPEC.md` §6.2.
- `systemd/battery-daemon.service` — the package-owned unit. It starts the
  daemon from `/app/share/scourge/packages/battery/bin/`, consumes
  `/run/power-telemetry/feed.sock` (`Wants/After power-telemetryd.service`),
  and uses the vendor CANService copy at
  `/app/share/scourge/packages/battery/bin/CANService`. The legacy unit and
  its `/rw_data/battery/bin/CANService` are adoption prior only.
- `vendor_pins.json` — the 260128 `/usr/bin/dbus-send` pin. Vendor bytes are
  never committed or bundled.
- `legacy_priors.json` — every known legacy component variant with its exact
  sha256/size/mode and the provenance of the artifact it was hashed from.
- `adopt_inventory.json` — the schema-2 A1 adoption inventory: absolute target
  paths, each component's pin source, the explicit set membership, the patched
  host variants and their restore candidates.
- `build_legacy_catalog.py` / `legacy_catalog.json` — the generator and the
  generated schema-2 catalog `scourge-pkg adopt` reads (see below). The
  manifest itself carries only the Phase 1A single
  `{legacy_id, inventory_path}` descriptor.
- `legacy_assets.json` / `legacy_assets.py` — owner-provided legacy asset
  intake (see below).
- `tests/` — manifest shape, signed bundle, Qt offscreen adapter tests, plus
  the legacy asset intake, legacy catalog and historical payload rebuild gates.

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

## Legacy adoption catalog (schema 2, offline)

`build_legacy_catalog.py` renders `legacy_catalog.json` from tracked evidence
only: `adopt_inventory.json` (paths, pin sources, set membership, restore
candidates), `legacy_priors.json` (exact variant pins), `vendor_pins.json` and
`legacy_assets.json`. It never reads a car, never opens a socket and invents no
hash; every pin it writes resolves to one of those files. The output is
validated against
`packages/manager/contract/adoption-catalog-v2.schema.json` plus the
cross-field rules the schema describes (paths under the inventory, exact
`/etc/systemd/system/<unit>` external files matching `service`, duplicate set
ids / paths / patched hashes, restore sources under the inventory or `/media`).

```sh
# render and validate (writes package/legacy_catalog.json)
python3 packages/battery/package/build_legacy_catalog.py

# re-read the committed catalog through the same rules
python3 packages/battery/package/build_legacy_catalog.py --validate
```

Rules that make it fail closed:

- A set is `captured` only with the recorded `owner-asset:<sha256>` /
  `legacy-installer:<sha256>` pin, at least one pinned file inside the
  inventory, an empty `blocked_by` and a linked intake set that is itself
  production-eligible (`owner-provided`/`installer-prior`, `production: true`,
  no blockers). The `intake_set_id` link is mandatory for a captured set: a
  `lab-only`, `vendor-pin`, `capture-pending`, unknown or absent intake record
  is a hard error, never an implied pass. A set that claims `captured` while
  the evidence disagrees is a hard error, so pending is never promoted by
  inference.
- A `capture-pending` set carries `legacy-installer:<sha256 of
  adopt_inventory.json>`: the pin names the tracked evidence document it was
  rendered from (reproduce with `sha256sum adopt_inventory.json`), not payload
  bytes. `adopt` refuses such a set.
- A2 members (host QML under `/app`) are reported with their reason and
  excluded from the A1 file list; a set whose only members are A2 is withheld
  instead of being written as a set that only looks adoptable.
- Each tracked patched `Advanced.qml` hash maps to exactly one restore pin.
  The repo stock backup `6ae95ac5…` is OEM-derived bytes the package never
  carries: it is emitted only because `adopt_inventory.json` declares it as an
  explicit `stock-backup` restore candidate, and the declared artifact must be
  a git-tracked path inside the repository that is re-hashed during generation
  — a stock candidate whose artifact is missing, ignored/untracked, or
  different is a failed gate, not a fallback. When your own
  `/rw_data/battery/backup/latest` holds different bytes, regenerate with
  `--restore-sha256 <sha> --restore-source <path> --restore-size <bytes>` so
  the mapping names your file.
- `--validate` re-reads the emitted catalog, runs the contract, cross-field and
  evidence checks, and prints one PASS/FAIL line. `tests/test_legacy_catalog.py`
  also fails when the committed catalog is stale; the priors freshness
  gate is `tests/test_manifest.py::test_tracked_priors_are_current`.

Current offline state: set `s2` is `capture-pending` (the installer
`manifest.md5`, the `micom-send`/`dbus-monitor` helper bytes and the
`backup/latest` owner-link target are not captured), set `s1` is withheld (its
only recorded member is host QML), and four host variants map to the explicit
stock restore candidate. Nothing here is car- or VM-validated.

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
authoritative; rerun `generate_manifest.py` after Battery source/QML changes,
refresh the priors and regenerate the legacy catalog (see below).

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

**Phase 1B plan evidence (historical 1.0.x manifest; the current 2.0.0
manifest additionally requires `scourge.power-telemetry@1`):** main `1263a56`
parses the fresh manifest and plans it successfully with the package-scope
vendor copy. A local plan against a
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

`manager_min` is `0.8.0`, matching `packages/manager/Cargo.toml`. Schema-2
adoption shipped in the `0.7.0` manager; the `0.8.0` platform adds stable
warning codes, the paired consent audit, `Installed.trust` and the real
`home-ui-refresh`. A2 `migrate` is implemented and offline-tested (car-pending);
the shipped Battery catalog example has `host_variants: []`, so a real restore
variant is an owner capture, and `remove_migrated` remains WIP/internal
(`docs/25` §4.1–4.2). The guard test
`tests/test_manifest.py::test_manager_min_is_within_the_platform_floor` fails
if the template drops below the 0.8.0 floor or claims a version the platform
does not provide. The package remains WIP: 2.0.0 has only the 2026-12-16 car
deployment smoke (basic status/feed checks); the only car-validated battery
behaviour is the 2026-12-08 preheat run, and 1.0.2 has synthetic-VM/offline
evidence only and is not car-validated.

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
  Raw preheat/charge curve logs are written to `/log_data/scourge/battery/`
  (unit `--curve-dir`), with 10 sessions per kind and a 4 MiB cap; they are
  logs, not package state. `status.json` is a transition/5-minute mirror, not
  a 1 Hz fsync loop.
- `/app/share/scourge/packages/battery/bin/CANService` is the package-owned
  vendor-copy destination and is hash-pinned; it is not a payload member. The
  legacy installer's `/rw_data/battery/bin/CANService` stays legacy-only.
- The exact released legacy daemon prior is
  `b16ad049…0082b0b` / `1165576` bytes; the in-tree build pin is provisional.
  `legacy_catalog.json` is the generated machine-readable adoption catalog for
  the `/rw_data/battery` runtime inventory plus the legacy installer's exact
  `/etc/systemd/system/battery-daemon.service` unit (the prior, not the managed
  unit that ships in `package/systemd/`). The legacy QML at `/app`
  is A2 `migrate`, never A1 adoption: its exact hashes stay in
  `legacy_priors.json`, the generator reports each A2 member as excluded, and
  the catalog omits it because A1 never touches `/app`.
  `legacy_catalog.example.json` stays the adoption fixture (one captured
  owner-asset set pinned to the released daemon) that
  `tests/test_adopt_fixture.py` adopts from, including the service
  stop/restore and adopted-receipt removal when given the owner-provided
  binary.

## Refresh after the Battery App branch lands

1. Rebuild `packages/battery/src/battery_daemon` from the settled source.
2. Run `python3 packages/battery/package/refresh_legacy_priors.py` (optionally
   `--include-daemon` only for a build-local provisional entry). Never remove
   old variant hashes; `tests/test_manifest.py` fails while the tracked file is
   stale.
3. Run `python3 packages/battery/package/build_legacy_catalog.py` so the
   committed catalog matches the refreshed evidence.
4. Re-run `generate_manifest.py`; inspect the new payload hashes and refresh the
   adapter Page/Tile imports if the Battery App changed its QML model surface.
5. Re-run `tests/run_all.sh` and the manager parser check.

## Tests

```sh
python3 packages/battery/package/tests/test_manifest.py -v
python3 packages/battery/package/tests/test_bundle.py -v
python3 packages/battery/package/tests/test_adapter_qt.py
python3 packages/battery/package/tests/test_legacy_catalog.py -v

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
`packages/battery/tests/`; the vcan daemon bench includes degraded-telemetry
refusal/zero-TX/recovery, and the package Qt adapter test covers degraded
Start-block/Stop-available behavior. No full car validation claim is made; the
2026-12-16 2.0.0 deployment is a WIP smoke only. See
`docs/38-installation-and-migration.md` for installation/migration (legacy
routes deprecated).
