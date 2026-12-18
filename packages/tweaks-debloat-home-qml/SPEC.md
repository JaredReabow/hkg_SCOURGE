# SPEC — tweaks-debloat-home-qml (POTENTIALLY UNSTABLE / PARTLY TESTED — WIP)


TARGET: Ioniq 5 Gen5W_L, firmware `NE_E.EUR.S5W_L.001.001.260128` (EU).

- Package id `tweaks-debloat-home-qml`, schema 2, class `mod`, scope `system`, lineage
  `scourge.tweaks-debloat-home-qml`, removable, `requires_reboot: true`.
- Relations require `ui.host.tweaks@1` and `tweaks.core@1`; no services,
  system_changes or operations; data directory
  `/rw_data/scourge/packages/tweaks-debloat-home-qml` (`purge_on_remove: false`).
- Embedded `ui.contributions@1` control: id
  `debloat.home-qml.enabled`, kind `toggle`, group `Debloat`, title
  `Tweak: Debloat - home-qml`, default `true`, `allow_driving: true`, apply service
  `tweaks-core`.
- Effect: Async off-screen Home QML/widget Loaders and optional faster skip-confirm cadence.
- Patches exact stock patterns with first-party shell/sed filters: `displayMarginBeginning: 0`, active async expression for off-screen pages, no eager page-2 pre-jump; adds `asynchronous: true` after the four Loader ids (`loadMap`, `load`, `evLoader`, `loaderAvwidget`).
- If `/rw_data/ioniqapp/qml/QHMI_HomeScreenMain_Advanced.qml` exists it is patched the same way; optional `Screen_AppStandbyClock_Confirm*.qml` files get 50 ms interval, 90-tick retry window and even-tick retry filter. Missing optional files are skipped and logged.
- Every patched file is snapshotted with exact bytes/mode/owner/xattrs and restored exactly on toggle-off/uninstall.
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
  validated 2026-12-16, and a live ApplicationLauncher restart rendered Home
  with the patched QML; full seven-plugin clean-boot validation pending, so no
  general car-validation claim is made.
