# SCOURGE package manager

Builder-side Rust workspace for the on-unit package manager and helper
services. Binaries are static musl; the unit has no Rust toolchain.

```sh
sh scripts/build.sh --fetch      # first build: vendor crates, then compile
sh scripts/test.sh               # host tests (pinned toolchain)
sh tests/test_gates_parity.sh    # table vs patch_validators/03b_patch_smack
sh tests/test_overlay.sh         # TOCTOU V0.7 / Unsigned V0.3 stage sets
sh scripts/stage_overlay.sh toctou-v0.7 /tmp/overlay
```

Outputs under `out/`: `bin/scourged`, `scourge-pkg`, `scourge-term`,
`scourge-micomd`, `scourge-logd`; `share/update_gates.json`; `systemd/*`.

The manager owns `/rw_data/scourge/state`, `backups`, `data`, `logs`,
`audit`, `trust`, and `config.json`. Binaries and units live under
`/app/share/scourge` and `/etc/systemd/system` in a V0.7 image.

No package-manager path is generally car-validated yet; the single-package `scourge-shot` 2026-12-12 evidence is separate. V0.7 is experimental; the supported runbook remains build 5. See
[`docs/25-package-platform.md`](../../docs/25-package-platform.md).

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

A real fresh-root install must use a capture observed on the owner's own unit
or on the external stock-init reference VM of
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
