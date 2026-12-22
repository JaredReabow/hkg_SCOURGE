# SPEC — DLT tweaks package (POTENTIALLY UNSTABLE / PARTLY TESTED — WIP)

> **POTENTIALLY UNSTABLE / PARTLY TESTED:** offline/VM-tested only; not
> car-validated. Keep these controls off if stability matters.

TARGET: Ioniq 5 Gen5W_L, 260128.

- Package id: `tweaks-dlt` (schema 2, class `mod`, scope `system`).
- Contribution host: `ui.host.tweaks@1`; backend: `tweaks.core@1` on 8091.
- Descriptor is embedded in `manifest.json["ui"]["contributions"]`; the
  packaged copy is `ui/contributions.json`.
- Payload installs the descriptor under
  `/rw_data/scourge/packages/tweaks-dlt/ui/`; the only `data[]` entry is that
  package-owned directory with `purge_on_remove: false`.
- No services, permissions, operations or `system_changes`.
- Controls:
  - `dlt.context` — `select`, group `Diagnostics`, default `none`, static
    fallback option `none` ("No DLT contexts"). GET `/control/dlt.context`
    supplies live `options` (`APID:CTID` / description) and multi-line
    `metadata` (context description, current level label and trace status,
    estimated log footprint). POST selects a live context; selection is
    runtime memory only.
  - `dlt.level` — `select`, group `Diagnostics`, default `4`, static options
    `0`..`6` with labels `0 Off` .. `6 Verbose`. GET reflects the selected
    context's cached level; POST validates `0..6`, invokes
    `dlt-control -u -l <level> -a <APID> -c <CTID> localhost` with fixed argv
    (no shell), updates cache and bumps `state_revision`.
- Writes are runtime-only: `/rw_data/dlt/dlt.conf` is never edited and a DLT
  level/context change does not rewrite `tweaks-core`'s `config.conf`.
- Log footprint: read-only scan of the newest up to 32 `*.dlt` files in
  `/log_data/dltlog` (lexicographic filename order), parsing the 16-byte
  storage header (`DLT\x01`) and big-endian message length; cached 30 s.
  Dynamic options JSON is bounded and valid, with UTF-8-safe object truncation
  and a `__truncated__` marker on overflow (host-tested 2026-12-22).
- WIP. Offline manager-plan/apply and host Qt 6 tests pass; Mode C research VM
  probes passed on 2026-12-15: fake `dlt-control`/synthetic records run
  `1797372626295855379`, and real vendor `dlt-daemon`/`dlt-system`/
  `dlt-control` run `1797373196692846077` (GET options/metadata/footprint,
  POST level 2 -> dlt-control `-j` reported `MGR  2  0`, config unchanged).
  Real-daemon probe script: `tests/vm_real_dlt_probe.sh`. Combined debloat
  Mode C run `1797375290091977976` also passed with A2/E1/E9 in the same boot.
  Not car-validated; no car evidence and full car DLT log-volume/policy
  behavior not measured.
