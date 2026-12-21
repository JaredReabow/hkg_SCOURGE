# SPEC — tweaks-debloat-ui-gate (POTENTIALLY UNSTABLE / PARTLY TESTED — WIP)


TARGET: Ioniq 5 Gen5W_L, firmware `NE_E.EUR.S5W_L.001.001.260128` (EU).

- Package id `tweaks-debloat-ui-gate`, schema 2, class `mod`, scope `system`, lineage
  `scourge.tweaks-debloat-ui-gate`, removable, `requires_reboot: true`.
- Relations require `ui.host.tweaks@1` and `tweaks.core@1`; no services,
  system_changes or operations; data directory
  `/rw_data/scourge/packages/tweaks-debloat-ui-gate` (`purge_on_remove: false`).
- Embedded `ui.contributions@1` control: id
  `debloat.ui-gate.enabled`, kind `toggle`, group `Debloat`, title
  `Tweak: Debloat - ui-gate`, default `true`, `allow_driving: true`, apply service
  `tweaks-core`.
- Effect: bounded `fastboot-ui-ready.service` gate and three non-UI background drop-ins; UI/audio/CarPlay/network/watchdog paths are never gated.
- Package files install the gate unit at `/etc/systemd/system/fastboot-ui-ready.service` (enabled, not started; manager removes it on uninstall) and the helper/script; all mutations are helper-managed and snapshot/restore exact.
- Gated additive drop-ins (after/wants `fastboot-ui-ready.service` + Nice=15): busybox-syslog (ExecStartPost reset), busybox-klogd (ExecStartPre reset), MediaBrowser. Earlier WIP revisions gated mediamanager/vbtd/credman/nua and used a 15 s systemd timeout that fired before the script failsafe; both were removed 2026-12-16.
- Critical/UI units are not gated here: `sinon`, `watchdogd`, `usb-automount`, `connman`, `iptables-manager`, `carplay_iAP2`, `carplay_mdnsd`, `CryptoService`, `dlt-system`, `mof`, `auditd`, `AudioManager`, `mediamanager`, `vbtd`, `credman`, `nua`.
- Gate script checks `/rw_data/tweaks/debloat/ui-gate/state`; when off it logs and exits 0 immediately. When active it waits bounded for `early-background` appearance/exit (default 8 appear ticks and 24 exit ticks at 0.25 s, ~8 s maximum) under a 30 s systemd TimeoutStartSec failsafe. Logs under `/log_data`.
- Authorization: installed under the owner-directed exact-snapshot
  debloat helper lane in docs/25 §2.6.1; all other platform rules stay
  unchanged. Parked-car apply/toggle exact restore and a clean reboot of the
  narrowed three-unit gate alongside `systemd-tune` (later marked **BREAKS UI LOAD — DO NOT USE** and uninstalled 2026-12-21) validated 2026-12-16;
  full seven-plugin clean-boot validation stays pending.
- Validation: host tests in `packages/common/test_debloat_plugins.py`
  (manifest/descriptor contract, helper enable/disable exact bytes/mode/xattr
  restore, edge gates), real-manager plan/apply/remove fixture in
  `packages/common/test_tweaks_platform_plan.py`, and Mode V
  vendor-systemd-225 lab fixture `tweaks-debloat-plugins` run
  `1797430031301218481` PASS is the pre-narrowing baseline (old seven-unit
  gate; narrowed VM rerun pending; disposable overlay). Parked-car persistent
  validation 2026-12-16: apply/toggle exact restore, uninstall/reinstall and a
  clean reboot with this narrowed gate plus the then-narrowed `systemd-tune` drop-ins (later marked **BREAKS UI LOAD — DO NOT USE** and uninstalled 2026-12-21)
  passed on the owner's car (Home UI, clock, network, audio, watchdog, CarPlay
  service, gate exited 0 via failsafe); full seven-plugin clean-boot
  validation remains pending.
