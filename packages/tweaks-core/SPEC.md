# SPEC — Tweaks core backend (WIP)

TARGET: Ioniq 5 Gen5W_L, 260128.

- Package id `tweaks-core`, schema 2, class `runtime`, scope `package`,
  lineage `scourge.tweaks-core`; provides `tweaks.core@1`.
- Payload installs `bin/tweaks-core` and `bin/wrandr` under
  `/app/share/scourge/packages/tweaks-core/bin/`, plus its own unit at
  `/etc/systemd/system/tweaks-core.service`.
- The unit starts the installed binary and creates `/rw_data/tweaks` for its
  log/config; core remains the sole writer of that tree.
- No UI tile, no contributions, no shared HomeScreen patch.
- `/control` and `/set` mutations require a fresh Park at the daemon; a
  client acknowledgement is not authorization.
- Manager plan/apply is exercised by
  `packages/common/test_tweaks_platform_plan.py`.
- WIP/offline-only; the binary is not car-validated and still carries
  monolithic config plus idle Reboot state fields.

- Tweaks controls/actions are intentionally usable while moving; the core
  control API has no Park gate. The manager adoption/install/migration path
  remains parked-gated. Config version 3 preserves all v2 keys.
