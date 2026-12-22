# WiFi package (`wifi`) — schema 2 package definition

**Status: WIP / offline-validated only.** No package-manager path is
car-validated. This package definition and its build/migration assets are the
first-class `wifi` identity from docs/25 §5; the legacy `packages/wifi1b/`
tree stays frozen so the existing Wifi1b installer and `packages/migrate`
keep their exact bytes and adoption inventory. The new package builds from
that tree through an explicit, tested rename map.

## What this directory contains

| Path | Purpose |
|---|---|
| `package.json` | package identity, ports and evidence labels |
| `manifest.template.json` | schema-2 manifest source; payload hashes are generated |
| `files.json` | payload → destination map, modes and prior-inventory sources |
| `inventory/wifi1b.inventory.tsv` | exact Wifi1b adoption inventory (managed files, owner data, account records) |
| `qml/…` | adapter-authoritative `Page.qml` and helpers (`Tile.qml` remains packaged for migration/compat but is not registered in `ui.tiles`; the Networking host tile owns the single Home Screen tile) |
| `systemd/` | `wifi-daemon.service` and first-party drop-ins |
| `migrate/wifi_migrate.sh` | legacy Wifi1b → `wifi` migration, dry-run and rollback |
| `scripts/` | source rename, manifest/inventory generation, icons, signing |
| `tests/` | manifest, rename/build, QML-contract and fake-root migration tests |

## Build

The build needs an owner-supplied static `dropbearmulti` (the target unit has
no toolchain). It never ships OEM bytes:

```sh
cd packages/wifi1b/package
SCOURGE_DROPBEAR=/path/to/dropbearmulti sh scripts/build_bundle.sh
```

For a local signed test bundle with a throw-away key:

```sh
openssl genpkey -algorithm ED25519 -out /tmp/opencode/wifi-key.pem
SCOURGE_DROPBEAR=/path/to/dropbearmulti \
SCOURGE_WIFI_SIGN_KEY=/tmp/opencode/wifi-key.pem \
SCOURGE_WIFI_KEY_ID=test-local \
sh scripts/build_bundle.sh --out /tmp/opencode/wifi-bundle
```

A shipping build must be signed. `--unsigned` exists only for local tests and
writes a bundle the manager must open with `--allow-unsigned`.

`--profile fresh` (default) emits `prior: absent` for destinations that do not
exist before a fresh install. `--profile migrate` resolves the `prior.any_of`
placeholders from the owner's captured Wifi1b inventory; if a required prior
hash is missing the build fails instead of inventing one. Build the migration
bundle only after mirroring the owner's installed `/rw_data/wifi1b` inventory
into `--legacy-inventory`.

## Migration

`migrate/wifi_migrate.sh` is the legacy (pre-manager) driver for the
`wifi-namespace-migrate@1` operation. It refuses when old WiFi is present or
active (run `packages/migrate` first; that flow is one-way), verifies the
Wifi1b inventory, snapshots, moves owner data, renames the account and unit,
retires the Wifi1b shared-QML patch, installs the adapter QML, rebuilds the
legacy registry bridge and writes `/rw_data/wifi/.scourge-wifi-package`.

- `--dry-run` prints the plan and writes nothing.
- `--rollback` restores the Wifi1b snapshot. Old WiFi is never restored.
- The marker makes a second run a no-op. Already-built `packages/migrate`
  sticks cannot be assumed to check it; do not reuse an old migrate stick
  after this marker exists.

## Evidence boundaries

Host tests prove manifest shape, deterministic payload hashes, source rename,
daemon status identity, QML contract text and fake-root migration/rollback.
They do **not** prove vendor Qt 5.4 rendering, radio behavior, AppHomeScreen
cache reload, or anything on a car. Those remain WIP/car-unvalidated.

## Validation status (this worktree)

- 43 always-on offline tests pass (44 with the optional Phase-1B planner test): manifest/generator, inventory, source rename and host
  daemon status, adapter QML contract, signed bundle build and fake-root
  migration/rollback/collision cases.
- The generated signed manifest was checked with the integration-line manager
  parser (`scourge-pkg plan` with a trusted test key). The parser accepts the
  schema-2 document; the Phase-1B planner deliberately returns
  `planner is not implemented yet` for `wifi-namespace-migrate@1`. That is the
  expected fail-closed result until the Phase-4 composite lands.
- No Rust toolchain is installed in this worktree, so the manager suite was not
  rebuilt here. The prebuilt integration-line `scourge-pkg` was used only for
  the parser/planner check above.
- The legacy registry bridge writes absolute manifest-authoritative QML paths
  and relative symlinks under the registry root. Its exact consumption by the
  adapter-spike registry reader is an integration-lane item; the manifest paths
  are the docs/25 §3 authority.
- Vendor Qt 5.4 rendering, radio/SMACK behavior, the external stock-init VM and
  all car steps remain unvalidated. No screen or car claim is made.

## Phase 1B planner result

On main `9c2bc34` the Phase 1B planner accepts the core fresh-install manifest
(a scratch copy without the Phase-4 adoption/namespace composite and the two
vendor-unit drop-ins). The verified run produced:

- `plan_id` `plan-a46aa860e5c7e2f9`
- `plan_sha256` `a46aa860e5c7e2f9df875567afd6bfb8f1aa4c9940cebbe7b6774947c62c5f15`
- `consent_fp` `c5813445cc4493d53c6b4984b16e9299370a9867e77763c78b45a49c1b4d61de`
- 15 file writes, 8 warnings, 5 of them hard (Home UI refresh, multi-step,
  package UI, scope system, unsigned test bundle)
- `registry_rev=0`, `trust=unsigned` (the test bundle was explicitly unsigned)

The shipping migration manifest still fails closed at `adopt` (adoption is
Phase 4), and the two vendor-unit drop-ins need a Phase-4 system change: on a
fresh unit `preserve-and-replace` has no existing destination to preserve.
Those are blockers, not planner bypasses. Run the optional check with:

```sh
SCOURGE_PKG_BIN=/path/to/scourge-pkg \
  python3 -m unittest tests.test_phase1b_plan -v
```

The full migration bundle remains for Phase 4; the legacy driver remains the
only executable migration path in this worktree.

### Manager adoption lane

A `--profile migrate` bundle also carries `catalog/legacy_catalog.json`
(**schema 2**, contract `packages/manager/contract/adoption-catalog-v2.schema.json`).

The generator is honest about what A1 adoption can represent for Wifi1b:

```sh
python3 scripts/generate_catalog.py \
  --inventory <captured wifi1b.inventory.tsv> \
  --out catalog/legacy_catalog.json
```

`legacy_catalog.json` is written only when the captured inventory pins at
least one A1 row, and a row is pinnable only with **one concrete sha256, a
size and a mode** (`managed` rows carry the optional sixth inventory column
for the size). Three outcomes are printed in the JSON report:

| Report `capture_status` | Meaning |
|---|---|
| `captured` | every A1 row is pinned; `scourge-pkg adopt wifi1b --approve` can match the set |
| `capture-pending` | some A1 rows are blocking; the catalog is written but `adopt` refuses it |
| `not-representable` | no A1 row is pinnable, so **no catalog is written** (`"catalog": null`) |

**The Wifi1b A1 lane does not cover the whole legacy install.** A1 adoption
takes `/rw_data/wifi1b` plus the exact `/etc/systemd/system/wifi1b-daemon.service`
file, nothing else. The `/app` host QML, the `carplay_mdnsd`/`connman` unit
drop-ins and the account rows are **A2 `migrate`** material: the generator
lists them under `excluded` with that reason and never emits them into the set.
Until the A2 migration command lands, the legacy driver
(`packages/migrate` → `migrate/wifi_migrate.sh`) remains the only executable
migration path; a `capture-pending` catalog is not an adoption claim.

Managed bytes are matched exactly, so a catalog that pins the released
inventory is only valid for that inventory. A `--profile migrate` bundle
built from the shipped template (unresolved `__PRIOR_*__` placeholders,
no size column) carries no catalog, and the build says so on stderr.

Directory metadata: the manager preserves mode/uid/gid for `/rw_data/wifi`
directories when moving owner data. Directory xattrs (for example SMACK
labels) are not copied by the transaction; verify them after migration or
fail the gate in the owning environment. File xattrs remain transaction
preserved.
