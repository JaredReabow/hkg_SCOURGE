# SCOURGE package manager

Builder-side Rust workspace for the on-unit package manager and helper
services. Binaries are static musl; the unit has no Rust toolchain. The
manager-first package build/install/verify/rollback runbook is
[`docs/38-installation-and-migration.md`](../../docs/38-installation-and-migration.md);
the schema-2 contract is [`docs/25`](../../docs/25-package-platform.md).

**Status:** no package-manager path is generally car-validated. The
single-package `scourge-shot` 2026-12-15 evidence is separate and limited to
the locally built 0.2.0→0.2.1 upgrade-bundle manifest sha256 `381cc679…` (the
committed fresh-install manifest `0b28af28…` stays `validation: offline-only`);
it discloses its CLI Park-check dev override and does not validate the
manager apply/repair path generally. Historical **build 5** is the only
car-validated firmware; current-tree builds default to **build 6 WIP**, and
TOCTOU V0.7 / Unsigned V0.3 / the V0.8 candidate are VM-tested only
(experimental or VM-qualified, not car-validated). No arbitrary "fresh image"
is claimed validated. See `docs/38` §5.

## Build and host tests

Run these commands from the **repository root**. Clean-checkout prerequisites:

- Builder tools: `bash`, `python3`, standard coreutils (`sha256sum`, `md5sum`),
  `readelf`, and `tar` (needed for `--stock-tar`). Fetching the pinned Rust
  toolchain uses `curl` or `wget`; `bash scripts/00_fetch_rust.sh
  --from-archive <dir>` seeds it offline.
- Gitignored `third_party/rust/`: fetch the pinned toolchain once with
  `bash scripts/00_fetch_rust.sh`. The first `build.sh --fetch` vendors crates
  into `third_party/rust/vendor/scourge-manager`; `build.sh` compiles with its
  own vendored Cargo config under `third_party/rust/build/scourge-manager` and
  `--offline` (reuse existing `third_party/` for offline builds). `test.sh` is
  a separate Cargo invocation: it sets
  `CARGO_HOME=third_party/rust/cargo-home` and
  `CARGO_TARGET_DIR=third_party/rust/build/manager-host` and runs `cargo test
  --workspace --locked` without `--offline`; it does not reuse `build.sh`'s
  vendor config and is **not guaranteed offline** (its cargo home needs the
  crates or registry access).
- Gitignored `config/update_gates.json`: **required before compile**
  (`crates/scourge-core/src/gates.rs` embeds it at compile time via
  `include_str!`) and for `test.sh`'s parity check. Generate it from the
  repository root with `python3 tools/gen_update_gates.py`:
  - without `--stock-tar` → binary-stub table with the SMACK facet
    unprovisioned (`record-at-build`); DeSMACK operations refuse until a stock
    hash is provisioned; this still supports the manager build and ordinary
    host/VM tests;
  - with `--stock-tar work/stock-plain.tar.gz` (the owner's own decrypted
    stock rootfs) → provisioned SMACK stock hash for sigfree/DeSMACK. The
    generator refuses to replace a provisioned table without `--stock-tar`.
  - Never commit the generated table or the stock tar. Neither generated
    state is a car-validation claim.

```sh
bash scripts/00_fetch_rust.sh                 # if the pinned toolchain is absent
python3 tools/gen_update_gates.py             # or --stock-tar <owner stock tar>
sh packages/manager/scripts/build.sh --fetch  # first build: vendor crates, then compile
sh packages/manager/scripts/build.sh          # compile + write records/manifests
sh packages/manager/scripts/test.sh           # host tests; needs gates; not guaranteed offline
sh packages/manager/tests/test_gates_parity.sh # table vs patch_validators/03b_patch_smack
sh packages/manager/tests/test_overlay.sh      # TOCTOU V0.7 / Unsigned V0.3 stage sets
SCOURGE_STOCK_QML=/path/to/owner-stock-Advanced.qml \
  sh packages/manager/scripts/stage_overlay.sh toctou-v0.7 /tmp/overlay  # experimental overlay
```

`stage_overlay.sh` produces experimental image-release overlays
(`toctou-v0.7` or `unsigned-v0.3`), not a package install or a build-5
rebuild; the V0.7 overlay needs an owner `SCOURGE_UI_OVERLAY` or
`SCOURGE_STOCK_QML` (or staged `work/stock-plain.tar.gz`). Both release
shapes are built/preflight/VM-booted only and not car-validated.

Outputs under `packages/manager/out/`:

- `bin/{scourged,scourge-pkg,scourge-launch,scourge-term,scourge-micomd,scourge-logd}`
  — static-musl binaries;
- `generation/` — hash-pinned candidate for `scourge-pkg self install` /
  `self apply`; `factory/` — the image-baked factory/recovery tree;
- `systemd/`, `share/update_gates.json` (copied from the generated
  `config/update_gates.json` or `SCOURGE_GATES_FILE`), `manifest.sha256` and
  per-tree `manager.json` records.

The manager owns `/rw_data/scourge/state`, `backups`, `data`, `logs`, `audit`,
`trust` and `config.json`. In a V0.7-class image, binaries/units live under
`/app/share/scourge` and `/etc/systemd/system`; a generation switch moves only
the `state/versions/current` selector. The image build never rewrites unit
files.

## Lifecycle

Use the canonical runbooks rather than duplicating command blocks here:

- package build, plan/consent/apply/verify, dependency order, removal and
  migration decisions: [`docs/38`](../../docs/38-installation-and-migration.md)
  §2–§4;
- manager generation handoff (`self status/install/apply/healthcheck/rollback/
  revert`), the upgrade fence and factory fallback:
  [`docs/30`](../../docs/30-recovery-contract.md) §4–§6 and `docs/38` §2.3;
- recovery refusals (exit 17/18), audit, support bundle and day-2 operations:
  [`docs/31`](../../docs/31-operations.md) §7 and `docs/38` §2.6;
- package discovery/resolution: `docs/29`. `source` never installs anything
  and has no trust store.

Critical warnings: no wildcard warning acceptance, `--force` or generic
package downgrade; unsigned bundles/`--allow-unsigned` are host/VM devloop
escapes, not the supported car-release path (the disclosed historical
single-package `scourge-shot` exception is in `docs/38` §5). Migrated-receipt
inverses and A1 label/link restore remain WIP/internal (`docs/25` §4). Recovery is `scourge-pkg recover`
and the documented factory/reflash paths; never clear a guard or marker by
hand. All generation/switch code remains host/VM-tested, not car-validated;
live systemd rotation on a real image is unproven (`docs/30` §7).

## OEM Home layout capture

The manager needs `/rw_data/scourge/ui/oem_layout.json` before it can publish
a Home layout (`crates/scourge-core/src/layout.rs`). `scripts/oem_layout.py`
validates or writes that owner-supplied map; it never invents occupied cells:

```sh
python3 packages/manager/scripts/oem_layout.py --validate oem_layout.json
python3 packages/manager/scripts/oem_layout.py --write oem_layout.json \
  --pages 3 --cells-per-page 12 --occupied 1:0 1:1 3:11 --all-apps
```

The schema is exactly `{pages, cells_per_page, occupied: [{page, cell}], all_apps}`.
`--validate` rejects unknown/missing keys, duplicate JSON object keys,
non-integer or boolean values, out-of-range coordinates, and duplicate cells.
`--write` renames a temporary file into place with mode 0644 and refuses
invalid input.

**Empty `occupied` fails closed.** The manager reads an empty list as "every
OEM cell is free" and would place custom tiles straight over the OEM grid, so
both `--write` and `--validate` refuse an empty capture unless `--synthetic`
is also passed. `--synthetic` asserts "this is synthetic/test data"; it is a
CLI-only warning, not a property of the file — the four-key schema has no field
to record it, so it is never persisted and must be repeated on every validation
of a synthetic capture. A synthetic capture is byte-indistinguishable from a
real one, and nothing downstream re-checks the claim.

A real manager-bearing install must use a capture observed on the owner's own
unit or on the external stock-init reference VM of
[`docs/24`](../../docs/24-reference-vm.md), which boots the unit's own
launcher stack. The SCOURGE `tools/vm` lab is **not** a source: its Home is
synthetic and its harness fabricates the capture. The stock
`QHMI_HomeScreenMain_Advanced.qml` builds its grid at runtime from
`AppHomeModel.prepareAdvancedDisplayList(...)` and carries no occupied-cell
list, so this tool has no `--from-qml` parser.
`packages/battery/backup/AppHomeScreen/` is a stock restoration backup kept for
hash reference, not an occupancy source, and `packages/battery/backup/hello/`
is already hello-patched.

A green `layout preflight` is not proof the capture exists: `preflight`
(`transaction.rs`) returns `Ok` when the file is absent, because a package may
install before the owner captures the layout. Only `layout`/`layout publish`
go through `layout::document`, which fails without the capture.
