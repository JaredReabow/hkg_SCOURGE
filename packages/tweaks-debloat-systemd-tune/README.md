# tweaks-debloat-systemd-tune (BREAKS UI LOAD — DO NOT USE)

> **BREAKS UI LOAD — DO NOT USE:** the owner marked this tweak as **breaks UI
> load** and uninstalled it from the car on 2026-12-21. Do not install, enable,
> or ship it as default-active. Its control is now `default: false` and core
> leaves a fresh install off; this WIP/experimental package has incomplete
> validation. The car no longer has the `tweaks-debloat-systemd-tune` package,
> its state tree, its drop-ins, or its generator replacements.



**Status: first-party schema-2 persistent Tweaks debloat plugin. Host tests
(including real-manager plan/apply/remove) and Mode V vendor-systemd-225 lab
fixture `tweaks-debloat-plugins` run `1797430031301218481` PASS on 2026-12-16
is the pre-narrowing baseline (narrowed VM rerun pending; disposable overlay).
Historical 2026-12-16 evidence (superseded 2026-12-21 by the owner's
**BREAKS UI LOAD — DO NOT USE** mark and car uninstall; do not rely on it):
parked-car apply/toggle and a clean reboot with the then-narrowed additive
0.1.2 drop-in set (with `ui-gate`) passed; 0.1.3 later removed the residual
`After=dbus.socket` line. Full seven-plugin clean-boot validation never
passed.**

This package formerly contributed a default-active Tweaks control; the control is now `default: false` (and core leaves a freshly installed copy off). It is marked **BREAKS UI LOAD — DO NOT USE**:
`Tweak: Debloat - systemd-tune` (group `Debloat`, `allow_driving: true`) applying through
`tweaks-core`. Mutations are performed by
`/app/share/scourge/packages/tweaks-debloat-systemd-tune/bin/debloat-apply.sh` with exact
bytes/mode/owner/xattr snapshots under `/rw_data/tweaks/debloat/systemd-tune/`;
toggle-off and uninstall (core reconciliation via the runtime restore copy)
restore exact originals. Logs stay under `/log_data`. See `SPEC.md` for the
exact effect inventory and validation evidence.
