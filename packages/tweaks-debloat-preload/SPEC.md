# SPEC — tweaks-debloat-preload (POTENTIALLY UNSTABLE / PARTLY TESTED — WIP)

TARGET: Ioniq 5 Gen5W_L, firmware `NE_E.EUR.S5W_L.001.001.260128` (EU).

- Package id `tweaks-debloat-preload`, schema 2, class `mod`, scope `system`, lineage
  `scourge.tweaks-debloat-preload`, removable, `requires_reboot: true`.
- Relations require `ui.host.tweaks@1` and `tweaks.core@1`; no services,
  system_changes or operations; data directory
  `/rw_data/scourge/packages/tweaks-debloat-preload` (`purge_on_remove: false`).
- Embedded `ui.contributions@1` control: id
  `debloat.preload.enabled`, kind `toggle`, group `Debloat`, title
  `Tweak: Debloat - preload`, default `true`, `allow_driving: true`, apply service
  `tweaks-core`.
- Effect: IONIQ 5 reordered preload schedule with the four A2 preloads deferred, plus the JIT AppLauncher wrapper. The SIGSTOP pause gate is **not** present on main (alternate research branch only); stopping AppLauncher at boot also stops its D-Bus service and stranded the boot splash on the car.
- Snapshots and replaces `/app/bin/AppLauncher.sh` (exact bytes/mode/owner/xattrs) with a first-party wrapper that keeps `QV4_MM_MAX_CHUNK_SIZE=16384`, deliberately omits `QV4_FORCE_INTERPRETER`/`QV4_NO_SSA`, and passes the stock boot/display argument 3 for the ordered schedule. There is no SIGSTOP pause gate in this branch. Live `ApplicationLauncher` restart with the wrapper and schedule rendered Home on 2026-12-16; a full seven-plugin clean boot remains pending.
- Writes `/rw_data/applaunch-config.json` from `config/applaunch-config.json`: the reordered IONIQ 5 candidate with AppNavi, AppEURadio, AppMediaPlayer and AppStandbyClock deferred (29 apps, all dependencies preserved); restores a pre-existing or absent prior exactly.
- Helper path: `/app/share/scourge/packages/tweaks-debloat-preload/bin/debloat-apply.sh`.
- Authorization: installed under the owner-directed exact-snapshot
  debloat helper lane in docs/25 §2.6.1; all other platform rules stay
  unchanged. Parked-car apply/toggle exact restore and a live
  ApplicationLauncher restart rendered Home (2026-12-16); full seven-plugin
  clean-boot validation pending.
- Validation: host tests in `packages/common/test_debloat_plugins.py`
  (manifest/descriptor contract, helper enable/disable exact bytes/mode/xattr
  restore, edge gates), real-manager plan/apply/remove fixture in
  `packages/common/test_tweaks_platform_plan.py`, and Mode V
  vendor-systemd-225 lab fixture `tweaks-debloat-plugins` run
  `1797430031301218481` PASS is the pre-narrowing baseline (narrowed VM
  rerun pending; disposable overlay). Parked-car apply/toggle exact restore
  and a live ApplicationLauncher restart rendered Home (2026-12-16); full
  seven-plugin clean-boot validation pending, so no general car-validation
  claim is made.
