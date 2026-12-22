# WiFi package (`wifi`) — schema 2 package definition

**Status: WIP / offline-validated only.** No package-manager path is
car-validated. This package definition and its build/migration assets are the
first-class `wifi` identity from docs/25 §5; the legacy `packages/wifi1b/`
tree stays for its existing installer, quarantined `packages/migrate` audit
bytes and adoption inventory. The new package builds from that tree through an
explicit, tested rename map. The manager-first lifecycle is
[`docs/38-installation-and-migration.md`](../../../docs/38-installation-and-migration.md);
this package remains WIP/offline-only and is not a car install instruction.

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

Build needs an owner-supplied static `dropbearmulti` (the target unit has no
toolchain) and, for a shipping bundle, the external Package Management signing
key/key id. It never ships OEM bytes or keys:

```sh
cd packages/wifi1b/package
make test    # offline manifest/generator, rename, QML-contract and fake-root migration tests

SCOURGE_DROPBEAR=/path/to/dropbearmulti \
SCOURGE_WIFI_SIGN_KEY=/path/to/owner-ed25519.pem \
SCOURGE_WIFI_KEY_ID=<owner-key-id> \
  sh scripts/build_bundle.sh --out <bundle-dir>
```

A shipping build must be signed and the signature verified by release
tooling; the output includes `manifest.json`, `manifest.sig`, `payload/` and
`SHA256SUMS`/`build.json`. `--unsigned` and `--test-priors` are local test
escapes only and produce bundles the manager opens only with `--allow-unsigned`
(never a car instruction; `docs/38`).

`--profile fresh` (default) emits `prior: absent` for destinations that do not
exist before a fresh install. `--profile migrate` resolves the `prior.any_of`
placeholders from the owner's captured Wifi1b inventory; if a required prior
hash is missing the build fails instead of inventing one. Build the migration
bundle only after mirroring the owner's installed `/rw_data/wifi1b` inventory
into `--legacy-inventory` (or `--prior-map`).

## Migration

`migrate/wifi_migrate.sh` is the WIP legacy (pre-manager) driver for the
`wifi-namespace-migrate@1` operation on a Wifi1b-only unit. It refuses with a
STOP when old WiFi is present or active: the historical `packages/migrate`
tool is **quarantined** (`docs/38` §3.1) — do not build or run it; **STOP and
preserve state**. It verifies the Wifi1b inventory, snapshots, moves owner
data, renames the account and unit, retires the Wifi1b shared-QML patch,
installs the adapter QML, rebuilds the legacy registry bridge and writes
`/rw_data/wifi/.scourge-wifi-package`.

```sh
# from repo root
sh packages/wifi1b/package/migrate/wifi_migrate.sh --dry-run --payload <bundle>/payload
sh packages/wifi1b/package/migrate/wifi_migrate.sh --approve --payload <bundle>/payload   # owner-approved, parked
sh packages/wifi1b/package/migrate/wifi_migrate.sh --rollback --approve --payload <bundle>/payload
```

- `--dry-run` prints the plan and writes nothing.
- `--rollback` restores the Wifi1b snapshot only. Old WiFi is never restored.
- The marker makes a second run a no-op. Older already-built quarantined
  `packages/migrate` sticks cannot be assumed to check it; do not reuse any
  legacy migrate stick after this marker exists.
- Host/fake-root only: not vendor-Qt or car-validated. See `docs/38` §3 and
  `docs/25` §5 for the decision matrix.

## Evidence boundaries

Host tests prove manifest shape, deterministic payload hashes, source rename,
daemon status identity, QML contract text and fake-root migration/rollback.
They do **not** prove vendor Qt 5.4 rendering, radio behavior, AppHomeScreen
cache reload, or anything on a car. Those remain WIP/car-unvalidated.

## Validation status

- Always-on offline tests cover manifest shape/generator, inventory,
  source rename, host daemon status, adapter QML contract, signed/unsigned
  test bundle build and fake-root migration/rollback/collision cases,
  including the historical dual old-WiFi/Wifi1b test fixture (`make test`;
  offline only, not a supported migration path).
- The manager has the `wifi-namespace-migrate@1` system change and
  `wifi` composite implemented offline; `docs/25` §8 records the dual
  migration/rollback offline evidence and its limits. `tests/test_phase1b_plan.py`
  is an optional historical planner check (set `SCOURGE_PKG_BIN`); it is not
  evidence that a car migration works.
- The legacy registry bridge writes absolute manifest-authoritative QML paths
  and relative symlinks under the registry root. Its exact consumption by the
  adapter-spike registry reader is an integration-lane item; the manifest paths
  are the docs/25 §3 authority.
- Vendor Qt 5.4 rendering, radio/SMACK behavior, the external stock-init VM and
  all car steps remain unvalidated. No screen or car claim is made. The full
  shipping migration manifest has not been exercised on a car; see below.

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
The A2 `scourge-pkg migrate` command and manager `wifi-namespace-migrate`
composite exist and are offline-tested, but those Wifi1b surfaces are not yet
catalogued for the whole legacy install. The WIP Wifi1b-only driver
(`migrate/wifi_migrate.sh`) remains offline/fake-root-tested only and refuses
old WiFi present; it is not a dual-install path. `packages/migrate` is
quarantined as unsupported (`docs/38` §3.1): if old WiFi is present, **STOP
and preserve state**; no supported dual migration path is provided. A
`capture-pending` catalog is not an adoption claim (`docs/25` §5, `docs/38`
§3).

Managed bytes are matched exactly, so a catalog that pins the released
inventory is only valid for that inventory. A `--profile migrate` bundle
built from the shipped template (unresolved `__PRIOR_*__` placeholders,
no size column) carries no catalog, and the build says so on stderr.

Directory metadata: the manager preserves mode/uid/gid for `/rw_data/wifi`
directories when moving owner data. Directory xattrs (for example SMACK
labels) are not copied by the transaction; verify them after migration or
fail the gate in the owning environment. File xattrs remain transaction
preserved.
