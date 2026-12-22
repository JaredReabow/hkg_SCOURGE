# sigfree — Signatureless Updates + DeSMACK

Protected platform package for the build-5 security model on
`NE_E.EUR.S5W_L.001.001.260128`. It ships no OEM bytes: the manager applies
`update-gates@1` (four binaries, eleven stubs) and `smack-permissive@1` from
`config/update_gates.json`.

```sh
sh scripts/build_payload.sh          # descriptor bundle (no OEM payload)
sh tests/test_sigfree.sh             # CLI apply/verify/protected removal
sh tests/test_stage.sh               # root stage with redirected paths
```

The package is image-baked on TOCTOU V0.7. On older builds it is applied by
the opt-in combo pre-stage or a standalone `run_stuff.sh` (legacy routes,
deprecated for new installs — see `docs/38-installation-and-migration.md`). Removal is
refused: the boot guard re-applies the updater stubs. The manual deployers
under `tools/update-debug/` remain the break-glass path.

Status: the eleven-stub normal-USB path is car-validated in build 5; the
package apply/repair path is offline-validated only. DeSMACK's post-boot
effect is still unmeasured (docs/08 gate 6); the SCOURGE Settings page has a
read-only probe.
