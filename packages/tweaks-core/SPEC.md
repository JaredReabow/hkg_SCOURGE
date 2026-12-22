# SPEC — Tweaks core backend (WIP)

TARGET: Ioniq 5 Gen5W_L, 260128.

- Package id `tweaks-core`, schema 2, class `runtime`, scope `package`,
  lineage `scourge.tweaks-core`; provides `tweaks.core@1`.
- Payload installs `bin/tweaks-core` and `bin/wrandr` under
  `/app/share/scourge/packages/tweaks-core/bin/`, plus its own unit at
  `/etc/systemd/system/tweaks-core.service`.
- The unit starts the installed binary and creates `/rw_data/tweaks` for its
  log/config; core is the authority for that tree and, per docs/25 §2.6.1,
  owns `/rw_data/tweaks/debloat/<short>/` while invoking only fixed-argv
  package helpers in each plugin's package namespace for exact snapshot/restore.
- No UI tile, no contributions, no shared HomeScreen patch.
- `/control` and `/set` mutations require a fresh Park at the daemon; a
  client acknowledgement is not authorization.
- Manager plan/apply is exercised by
  `packages/common/test_tweaks_platform_plan.py`.
- WIP; the binary still carries monolithic config plus idle Reboot state
  fields. Owner-car parked debloat evidence (`tweaks-core` 0.2.4, 2026-12-16)
  covers apply/remove, control API, exact restore and a narrowed two-plugin
  clean reboot only; all-seven reboots hung at the Hyundai logo and full
  seven-plugin clean-boot/car validation is pending.
  `tweaks-debloat-systemd-tune` is BREAKS UI LOAD — DO NOT USE (uninstalled
  2026-12-21). The 2026-12-22 safety reconciliation fixes are host/VM-tested
  only.

- Tweaks controls/actions are intentionally usable while moving; the core
  control API has no Park gate. The manager adoption/install/migration path
  remains parked-gated. Config version 3 preserves all v2 keys.
- DLT controls `dlt.context` and `dlt.level` (WIP): `dlt.context` GET returns
  `options` + multi-line `metadata` (context description, level label/trace,
  footprint) and POST selects a live `APID:CTID` (runtime memory only);
  `dlt.level` GET is the selected context's cached level, POST validates 0..6
  and invokes fixed-argv `dlt-control -u -l <level> -a <APID> -c <CTID>
  localhost`. `dlt_control_path` and `dlt_log_dir` are config keys with
  defaults `/usr/bin/dlt-control` and `/log_data/dltlog`; existing configs
  without them use defaults. Options JSON is bounded and valid, with
  UTF-8-safe object truncation on overflow. No write to
  `/rw_data/dlt/dlt.conf` and no `config.conf` rewrite on DLT writes.
  Footprint scans newest up to 32 `.dlt`
  files (lexicographic) with 16-byte `DLT\x01` storage header / big-endian
  message length, cached 30 s; loginfo cache ~1.5 s. Offline + Mode C research
  VM fake-tool probe (`1797372626295855379`), real vendor daemon probe
  (`1797373196692846077`) and combined debloat run (`1797375290091977976`)
  passed; car validation pending.


- Debloat plugin control API: seven hardcoded control ids
  `debloat.<short>.enabled` for `preload`, `dlt-throttle`, `home-qml`,
  `plugin-trim`, `smack-cache`, `ui-gate`, `systemd-tune`. `GET
  /control/<id>` returns boolean `value`; `POST` validates a strict boolean,
  runs `/app/share/scourge/packages/tweaks-debloat-<short>/bin/debloat-apply.sh
  enable|disable` with a fixed argv (no shell), persists `on|off` under
  `/rw_data/tweaks/debloat/<short>/state`, and bumps `state_revision` on a
  changed state. Default state when absent is **active** for the six
  default-active plugins and **inactive** for `tweaks-debloat-systemd-tune`
  (marked BREAKS UI LOAD — DO NOT USE); core writes `off` for a fresh install
  of a default-inactive plugin without running its helper.
- Startup plus 1 s main-loop reconciliation exists only in long-running daemon
  mode; one-shot `--status`, `--set` and `--once` do not invoke helpers or
  mutate debloat state. Reconciliation checks the installed helper path
  (not merely a leftover directory), enables default-active plugins, records
  default-inactive plugins off without applying them, retries pending
  transitions, and on package removal invokes the runtime
  copy `/rw_data/tweaks/debloat/<short>/apply.sh disable` before deleting the
  state tree. Helpers enforce strict payload identity, mode/ownership/xattr
  verification and atomic per-file/per-plugin markers, re-apply changed
  payloads, and reject an unverified restore before clearing snapshots.
  Failed helper runs keep the previous state (or leave a default-active
  plugin without an `off` state so it retries), and log under
  `/log_data/debloat-core.log`; helper logs use `/log_data/debloat-<short>.log`.
  Uninstall cleanup restores whenever snapshots exist even if an earlier
  helper was interrupted before writing its `applied` marker, and refuses to
  delete a snapshot tree when the runtime restore copy is unavailable.
- Target root for tests is `TWEAKS_TARGET_ROOT` (unset in production `/`);
  helper env carries `DEBLOAT_ROOT`, `DEBLOAT_STATE_DIR`.
- Host tests in `packages/common/test_debloat_plugins.py` cover daemon-only
  reconciliation, payload identity, atomic markers and unverified-restore
  refusal; the manager fixture is
  `packages/common/test_tweaks_platform_plan.py`; Mode V
  vendor-systemd-225 lab fixture `tweaks-debloat-plugins` run
  `1797430031301218481` PASS is the pre-narrowing baseline (narrowed VM rerun
  pending). Parked-car apply/remove and control/helper tests passed
  2026-12-16; all-seven reboots hung at the Hyundai logo and full seven-plugin
  clean-boot validation pending. `systemd-tune` is BREAKS UI LOAD — DO NOT
  USE.
