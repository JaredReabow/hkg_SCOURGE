# SCOURGE packages

This directory is the multi-package home for SCOURGE's on-unit software. Two
install lanes coexist:

| Lane | Shape | Install |
|---|---|---|
| Legacy failsafe | `packages/<name>/scripts/run_stuff.sh` + `build_payload.sh`, assembled into a USB tree by `compose.sh` | initial-root USB stick, reboot/failsafe |
| Schema-2 manager | `packages/<name>/manifest.json` + `payload/`, built into a clean bundle | `scourge-pkg plan` / `apply` on a car that already runs the manager |

Most packages belong to one lane; `sigfree` carries both a manifest and a
legacy installer. The manager lane is the right choice for small utilities that
do not need a USB cycle or a QML/tile install; the legacy lane remains for the
car-validated boot-time installers. The manager apply/repair
path is WIP; see `docs/25-package-platform.md`.

## Manager-lane packages

| Package | What | Status |
|---|---|---|
| [`scourge-shot`](scourge-shot/) | Live Weston UI screenshots from the car shell into `/log_data/scourge/screenshots` (100 MiB rotation); `scourge-shot-put` desktop puller | Car-validated 2026-12-15 on 260128 for install/capture/pull and rotation (v0.2.1; single package; CLI used the issue-#10 dev override); host tests pass; see `scourge-shot/docs/STATUS.md` and `docs/32-car-devloop.md` |
| [`net-tools`](net-tools/) | `scp`, `sftp` and static `wget` front-ends for the installed wifi SSH core; **legacy live installer** because schema-2 files cannot target `/usr/bin` or `/usr/libexec`; no daemon, listener, account or service | WIP — offline-validated only, car pending; 10/10 host tests including fake-root install/symlink+destination refusal/tamper/uninstall; see `net-tools/README.md` |
| [`connect-ui`](connect-ui/) | WIP read-only Connect page shell (passive tile/page; no daemon, service or command bridge) | WIP — schema-2 package skeleton; offline/contract tests only; not car-validated |

`scourge-shot` is the current template for a manager-lane utility:

```text
manifest.json            schema-2 identity, payload, file and prior gates
payload/                 files referenced by the manifest
scripts/verify_bundle.py offline hash/scope gate
scripts/build_bundle.sh  out/bundle/<id> (manifest.json + payload/ only)
tests/                   host tests and protocol checks
```

Build and verify:

```sh
make -C packages/scourge-shot test
make -C packages/scourge-shot bundle   # fresh install (prior: absent)
make -C packages/scourge-shot bundle-upgrade PRIOR=<installed-sha256>
```

The bundle contains only `manifest.json` and `payload/`; package docs, host
tools and tests stay in the source tree. The manager is the authoritative
validator (`scourge-pkg plan <bundle> --allow-unsigned`); the offline script
catches stale hashes before the bundle reaches a car.

## Legacy packages

Battery, WiFi, Tweaks/Reboot, Java, AirPlay and the platform packages retain
their existing installers and runbooks. Start with `docs/07-packages.md`,
`docs/06-run-stuff.md` and `docs/25-package-platform.md`; `compose.sh` builds
the combo USB stick for the selected set.
