# Rust daemon template

> **Legacy USB authoring lane — deprecated for new installs.** The generated
> USB tree below is the legacy build-5 failsafe package shape, retained for
> existing installs, recovery and tests. New packages should start with the
> manager-first lifecycle in
> [`docs/38-installation-and-migration.md`](../../../docs/38-installation-and-migration.md),
> which requires a pre-existing, trusted manager with matching firmware,
> architecture and manager configuration plus signed release/trust inputs.
> This kit's build/installer checks are offline/host-only evidence, not
> manager-lane, vendor-Qt or car validation.

Copy this directory to a new project, then edit at least:

- `Cargo.toml` (`name`, `version`, `description`, dependencies)
- `scourge-app.env` (`APP_NAME`, `APP_VERSION`, `APP_BIN`, `APP_SERVICE`,
  `APP_DATA_DIR`, description)
- `src/main.rs`
- `service/my-daemon.service` (rename it to `$APP_SERVICE` and fix
  `ExecStart`)

Build and package on the builder host:

```sh
bash scripts/00_fetch_rust.sh
bash tools/rust/scripts/package_app.sh path/to/project --fetch \
    --out third_party/rust/out/my-daemon-usb
```

The first `--fetch` resolves and vendors crates (network) and writes
`Cargo.lock`; commit the lockfile. Later builds are offline
(`cargo build --release --locked --offline`).

The deployed binary is static musl. The head unit needs no Rust toolchain
and no Rust runtime. See `docs/19-rust-apps.md` for the legacy authoring
walkthrough and
[`docs/38-installation-and-migration.md`](../../../docs/38-installation-and-migration.md)
for the manager-first package lifecycle.
