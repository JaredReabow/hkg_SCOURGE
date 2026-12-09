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

No package-manager path is car-validated yet. V0.7 is experimental; the supported runbook remains build 5. See
[`docs/25-package-platform.md`](../../docs/25-package-platform.md).

## OEM Home layout capture

The manager refuses to place a custom tile without `/rw_data/scourge/ui/oem_layout.json`
(`crates/scourge-core/src/layout.rs`). `scripts/oem_layout.py` validates or
writes that owner-supplied map; it never invents occupied cells:

```sh
python3 packages/manager/scripts/oem_layout.py --validate oem_layout.json
python3 packages/manager/scripts/oem_layout.py --write oem_layout.json \
  --pages 3 --cells-per-page 12 --occupied 1:0 1:1 3:11 --all-apps
```

The schema is exactly `{pages, cells_per_page, occupied: [{page, cell}], all_apps}`.
`--validate` rejects unknown/missing keys, non-integer or boolean values,
out-of-range coordinates, and duplicate cells. `--write` renames a temporary
file into place with mode 0644 and refuses invalid input.

A real fresh-root install must use a capture read from the owner's stock unit
or VM lab. The stock `QHMI_HomeScreenMain_Advanced.qml` builds its grid at
runtime from `AppHomeModel.prepareAdvancedDisplayList(...)` and carries no
occupied-cell list, so this tool has no `--from-qml` parser. The QML under
`packages/battery/backup/AppHomeScreen/` is a test-only hash reference, and
`packages/battery/backup/hello/` is already hello-patched. An empty `occupied`
list is valid only for a synthetic/test image: `--write` requires `--synthetic`
and prints a warning, and `--validate` notes it.
