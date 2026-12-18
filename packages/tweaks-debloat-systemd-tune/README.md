# tweaks-debloat-systemd-tune (POTENTIALLY UNSTABLE / PARTLY TESTED — WIP)
> **POTENTIALLY UNSTABLE / PARTLY TESTED:** this WIP plugin has host/VM evidence and limited parked-car toggle/restore checks, but a full seven-plugin car clean-boot has not validated. Keep its control off if stability matters.


**Status: first-party schema-2 persistent Tweaks debloat plugin. Host tests
(including real-manager plan/apply/remove) and Mode V vendor-systemd-225 lab
fixture `tweaks-debloat-plugins` run `1797430031301218481` PASS on 2026-12-16
is the pre-narrowing baseline (narrowed VM rerun pending; disposable overlay).
Parked-car apply/toggle + a clean reboot with the narrowed safe additive
0.1.2 drop-in set (with `ui-gate`) passed on 2026-12-16; 0.1.2 still carried
the residual `After=dbus.socket` line, and 0.1.3 removes it so the final
drop-ins are strictly Service-Nice-only; full seven-plugin clean-boot
validation remains pending.**

This package contributes the default-active Tweaks control
`Tweak: Debloat - systemd-tune` (group `Debloat`, `allow_driving: true`) applying through
`tweaks-core`. Mutations are performed by
`/app/share/scourge/packages/tweaks-debloat-systemd-tune/bin/debloat-apply.sh` with exact
bytes/mode/owner/xattr snapshots under `/rw_data/tweaks/debloat/systemd-tune/`;
toggle-off and uninstall (core reconciliation via the runtime restore copy)
restore exact originals. Logs stay under `/log_data`. See `SPEC.md` for the
exact effect inventory and validation evidence.
