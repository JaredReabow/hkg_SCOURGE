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
