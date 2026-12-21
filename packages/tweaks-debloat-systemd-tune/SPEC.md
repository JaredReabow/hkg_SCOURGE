# SPEC — tweaks-debloat-systemd-tune (BREAKS UI LOAD — DO NOT USE)

> **BREAKS UI LOAD — DO NOT USE:** marked by the owner as breaking UI load and
> uninstalled from the owner's car on 2026-12-21. Do not install or enable; the
> package remains WIP/experimental with incomplete boot validation.



TARGET: Ioniq 5 Gen5W_L, firmware `NE_E.EUR.S5W_L.001.001.260128` (EU).

- Package id `tweaks-debloat-systemd-tune`, schema 2, class `mod`, scope `system`, lineage
  `scourge.tweaks-debloat-systemd-tune`, removable, `requires_reboot: true`.
- Relations require `ui.host.tweaks@1` and `tweaks.core@1`; no services,
  system_changes or operations; data directory
  `/rw_data/scourge/packages/tweaks-debloat-systemd-tune` (`purge_on_remove: false`).
- Embedded `ui.contributions@1` control: id
  `debloat.systemd-tune.enabled`, kind `toggle`, group `Debloat`, title
  `Tweak: Debloat - systemd-tune`, **default `false`** (marked BREAKS UI LOAD —
  DO NOT USE; core leaves a fresh install off), `allow_driving: true`, apply
  service `tweaks-core`.
- Effect: additive priority-only Nice drop-ins plus hash-gated no-op replacements for six unused generators; no ordering or DefaultDependencies overrides.
- Helper-managed additive drop-ins for 7 units, all Service-Nice-only with no `Unit` section, `DefaultDependencies`, ordering, or gate dependencies: `Nice=-10` on dbus.service, pas-daemon.service, dbus-com.lge.car.micom.service, Dbuslaunch.service, ApplicationLauncher.service; `Nice=15` on the background DLT loggers dlt.service and dlt-system.service.
- Critical/watch/audio/network paths are untouched: no drop-in for carplay_iAP2, carplay_mdnsd, CryptoService, connman, iptables-manager, mof, usb-automount, auditd, AudioManager, smack.mount, smack.service, smack-setup.service, dbus.socket, mediamanager, credman, vbtd, nua, `sinon` or `watchdogd`. (Earlier WIP revisions overrode DefaultDependencies/ordering on core boot units and lowered priority on critical paths; that caused boot-service ordering failures on the car and was removed 2026-12-16.)
- Six generators under `/lib/systemd/system-generators/` (systemd-dbus1, debug, gpt-auto, hibernate-resume, rc-local, system-update) are hash-pinned against the vendor ELF hashes and replaced with executable (`0755`) first-party no-op shell scripts; exact originals (bytes/mode/owner/xattrs) restore on toggle-off/uninstall. systemd 225 lab run confirms no 0644-shadow; no `/etc` shadow files are used.
- Pre-existing foreign drop-in files are preserved; helper drop-ins and created directories are removed cleanly. Logs under `/log_data`.
- Authorization: installed under the owner-directed exact-snapshot
  debloat helper lane in docs/25 §2.6.1; all other platform rules stay
  unchanged. Historical 2026-12-16 evidence (superseded 2026-12-21:
  **BREAKS UI LOAD — DO NOT USE**): parked-car apply/toggle exact restore and
  a clean reboot with the then-narrowed 0.1.2 set (with `ui-gate`) passed;
  0.1.3 later dropped the residual `After=dbus.socket` line. Full seven-plugin
  clean-boot validation never passed; the owner marked the package and
  uninstalled it from the car on 2026-12-21.
- Validation: host tests in `packages/common/test_debloat_plugins.py`
  (manifest/descriptor contract, helper enable/disable exact bytes/mode/xattr
  restore, edge gates), real-manager plan/apply/remove fixture in
  `packages/common/test_tweaks_platform_plan.py`, and Mode V
  vendor-systemd-225 lab fixture `tweaks-debloat-plugins` run
  `1797430031301218481` PASS is the pre-narrowing baseline (old 20-dropin set;
  narrowed VM rerun pending; disposable overlay). Historical 2026-12-16
  parked-car evidence (superseded by the 2026-12-21 **BREAKS UI LOAD — DO NOT
  USE** mark and uninstall): apply/toggle/uninstall/reinstall and a clean
  reboot with the narrowed 0.1.2 drop-in set plus `ui-gate` passed; full
  seven-plugin clean-boot validation remained pending.
