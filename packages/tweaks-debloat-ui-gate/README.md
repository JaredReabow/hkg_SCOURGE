# tweaks-debloat-ui-gate (POTENTIALLY UNSTABLE / PARTLY TESTED — WIP)
> **POTENTIALLY UNSTABLE / PARTLY TESTED:** this WIP plugin has host/VM evidence and limited parked-car toggle/restore checks, but a full seven-plugin car clean-boot has not validated. Keep its control off if stability matters.


**Status: first-party schema-2 persistent Tweaks debloat plugin. Host tests
(including real-manager plan/apply/remove) and Mode V vendor-systemd-225 lab
fixture `tweaks-debloat-plugins` run `1797430031301218481` PASS on 2026-12-16
is the pre-narrowing baseline (narrowed VM rerun pending; disposable overlay).
Parked-car apply/toggle + a clean reboot with the narrowed three-unit gate
(and the then-narrowed `systemd-tune`, later marked **BREAKS UI LOAD — DO NOT USE** on 2026-12-21 and uninstalled from the car) passed on 2026-12-16; full seven-plugin clean-boot
validation remains pending.**

This package contributes the default-active Tweaks control
`Tweak: Debloat - ui-gate` (group `Debloat`, `allow_driving: true`) applying through
`tweaks-core`. Mutations are performed by
`/app/share/scourge/packages/tweaks-debloat-ui-gate/bin/debloat-apply.sh` with exact
bytes/mode/owner/xattr snapshots under `/rw_data/tweaks/debloat/ui-gate/`;
toggle-off and uninstall (core reconciliation via the runtime restore copy)
restore exact originals. Core reconciles only in daemon mode; one-shot modes
never mutate state, and helpers verify payload identity/mode/owner/xattrs,
write atomic markers and reject unverified restores before clearing snapshots
(2026-12-22 host/VM-tested only). All-seven car clean boot is not validated
(all-seven reboots hung at the logo); keep the control off if stability
matters. Logs stay under `/log_data`. See `SPEC.md` for the
exact effect inventory and validation evidence.
