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
| `qml/…` | adapter-authoritative `Tile.qml` / `Page.qml` and package-local helpers |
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

- 43 offline tests pass: manifest/generator, inventory, source rename and host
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
