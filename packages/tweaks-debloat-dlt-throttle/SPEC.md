# SPEC — tweaks-debloat-dlt-throttle (POTENTIALLY UNSTABLE / PARTLY TESTED — WIP)


TARGET: Ioniq 5 Gen5W_L, firmware `NE_E.EUR.S5W_L.001.001.260128` (EU).

- Package id `tweaks-debloat-dlt-throttle`, schema 2, class `mod`, scope `system`, lineage
  `scourge.tweaks-debloat-dlt-throttle`, removable, `requires_reboot: true`.
- Relations require `ui.host.tweaks@1` and `tweaks.core@1`; no services,
  system_changes or operations; data directory
  `/rw_data/scourge/packages/tweaks-debloat-dlt-throttle` (`purge_on_remove: false`).
- Embedded `ui.contributions@1` control: id
  `debloat.dlt-throttle.enabled`, kind `toggle`, group `Debloat`, title
  `Tweak: Debloat - dlt-throttle`, default `true`, `allow_driving: true`, apply service
  `tweaks-core`.
- Effect: Persistent DLT boot-throttle keys in `/rw_data/dlt/dlt.conf`; runtime `tweaks-dlt` controls stay separate.
- Helper transforms only the three stock keys: `ContextLogLevel = 2`, `ForceContextLogLevelAndTraceStatus = 1`, `LoggingMode = 0`; all other lines are preserved.
- Gate requires a regular non-symlink file containing all three keys; exact original bytes/mode/owner/xattrs are snapshotted and restored on toggle-off/uninstall.
- Authorization: installed under the owner-directed exact-snapshot
  debloat helper lane in docs/25 §2.6.1; all other platform rules stay
  unchanged. Parked-car apply/toggle exact restore validated 2026-12-16;
  full seven-plugin boot validation pending.
- Validation: host tests in `packages/common/test_debloat_plugins.py`
  (manifest/descriptor contract, helper enable/disable exact bytes/mode/xattr
  restore, edge gates), real-manager plan/apply/remove fixture in
  `packages/common/test_tweaks_platform_plan.py`, and Mode V
  vendor-systemd-225 lab fixture `tweaks-debloat-plugins` run
  `1797430031301218481` PASS is the pre-narrowing baseline (narrowed VM
  rerun pending; disposable overlay). Parked-car apply/toggle exact restore
  validated 2026-12-16; full seven-plugin clean-boot validation pending, so no
  general car-validation claim is made.
