# SPEC — tweaks-debloat-smack-cache (POTENTIALLY UNSTABLE / PARTLY TESTED — WIP)


TARGET: Ioniq 5 Gen5W_L, firmware `NE_E.EUR.S5W_L.001.001.260128` (EU).

- Package id `tweaks-debloat-smack-cache`, schema 2, class `mod`, scope `system`, lineage
  `scourge.tweaks-debloat-smack-cache`, removable, `requires_reboot: true`.
- Relations require `ui.host.tweaks@1` and `tweaks.core@1`; no services,
  system_changes or operations; data directory
  `/rw_data/scourge/packages/tweaks-debloat-smack-cache` (`purge_on_remove: false`).
- Embedded `ui.contributions@1` control: id
  `debloat.smack-cache.enabled`, kind `toggle`, group `Debloat`, title
  `Tweak: Debloat - smack-cache`, default `true`, `allow_driving: true`, apply service
  `tweaks-core`.
- Effect: Cached SMACK setup via first-party sentinel-label wrapper; vendor `/etc/smack_setup.sh` stays untouched.
- Helper creates `/etc/systemd/system/smack-setup.service.d/zz-scourge-smack-cache.conf` pointing `smack-setup.service` at `/app/share/scourge/packages/tweaks-debloat-smack-cache/bin/smack-cache.sh`; pre-existing foreign files are refused, our drop-in and created directories are removed exactly on toggle-off/uninstall.
- Wrapper cache hit requires the `SMACK64EXEC=Privileged` marker and four sentinel labels; a miss runs vendor `/etc/smack_setup.sh` unchanged and propagates status. On hit it refreshes transient labels and preserves optUNECE and `/etc/smack_permissive` bring-up/onlycap behavior; no stamp/state file is created.
- State-off marker delegation is checked in the wrapper so even before daemon-reload a disabled plugin runs the vendor script unchanged. Logs stay under `/log_data`.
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
  validated 2026-12-16 and cache-hit boot logs were observed on the car; full
  seven-plugin clean-boot validation pending, so no general car-validation
  claim is made.
