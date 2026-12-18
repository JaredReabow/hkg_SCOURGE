# SPEC — tweaks-debloat-plugin-trim (POTENTIALLY UNSTABLE / PARTLY TESTED — WIP)


TARGET: Ioniq 5 Gen5W_L, firmware `NE_E.EUR.S5W_L.001.001.260128` (EU).

- Package id `tweaks-debloat-plugin-trim`, schema 2, class `mod`, scope `system`, lineage
  `scourge.tweaks-debloat-plugin-trim`, removable, `requires_reboot: true`.
- Relations require `ui.host.tweaks@1` and `tweaks.core@1`; no services,
  system_changes or operations; data directory
  `/rw_data/scourge/packages/tweaks-debloat-plugin-trim` (`purge_on_remove: false`).
- Embedded `ui.contributions@1` control: id
  `debloat.plugin-trim.enabled`, kind `toggle`, group `Debloat`, title
  `Tweak: Debloat - plugin-trim`, default `true`, `allow_driving: true`, apply service
  `tweaks-core`.
- Effect: Empties six inapplicable EU AssistantWindow `.pluginspec` files.
- Paths: CCSSportsWidget, DriverTalkWidget, PHEVVehicleOSDWidget, WorldCupWidget, OlympicsWidget and NModeAwWidget under `/app/plugins/`.
- Each existing spec is snapshotted (bytes/mode/owner/xattrs) then replaced by a zero-byte file preserving metadata; toggle-off/uninstall restores the exact original specs. Absent paths are skipped and logged.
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
