# DLT tweaks package (WIP)

> **POTENTIALLY UNSTABLE / PARTLY TESTED — WIP:** offline/VM-tested only; not car-validated; keep the controls off if stability matters.


**Status: WIP. Schema-2 manifest with embedded `ui.contributions@1`;
manager-plan/apply validated offline, host QML covered by offscreen Qt 6 tests,
and the `tweaks-core` DLT controls proved in Mode C research VM runs on
2026-12-15 with (a) fake `dlt-control`/synthetic offline records
(`1797372626295855379`) and (b) the real vendor `dlt-daemon`, `dlt-system`
and `dlt-control` (`1797373196692846077`, synthetic offline record; context
list/level set/readback matched dlt-control `-j`). Not car-validated; vendor
`dlt-daemon` behavior on the car (its full `/rw_data/dlt/dlt.conf`, context
set and log volume) remains unmeasured.**

Package id `tweaks-dlt`. It provides two control contributions to
`ui.host.tweaks@1` and requires `tweaks.core@1`. Controls apply through the
platform-owned `tweaks-core` service; descriptors never carry URLs and no
package QML or shared HomeScreen file is loaded.

- manifest: `manifest.json` (schema 2, descriptor embedded in
  `ui.contributions`)
- packaged copy: `ui/contributions.json`
- installed descriptor:
  `/rw_data/scourge/packages/tweaks-dlt/ui/contributions.json`
- package data: `/rw_data/scourge/packages/tweaks-dlt` (`purge_on_remove: false`)
- services / privileged system changes: none
- controls: `dlt.context`, `dlt.level`

## Semantics

- `dlt.context` selects one live DLT context (`APID:CTID`) reported by
  `dlt-control -u -j localhost`. The descriptor carries only a static
  fallback option (`none` / "No DLT contexts"); the host page replaces the
  options at runtime from `GET /control/dlt.context` (`options` and
  `metadata`) without changing the `ui.contributions@1` schema.
- `dlt.level` applies level `0` (Off) through `6` (Verbose) to the selected
  context through `dlt-control -u -l <level> -a <APID> -c <CTID> localhost`.
  Static options in the descriptor cover all seven levels.
- **Runtime-only:** `dlt-daemon` resets per-context levels when it restarts.
  `tweaks-core` never edits `/rw_data/dlt/dlt.conf`; the runtime context
  selection lives in daemon memory only.
- Metadata shows the selected context description, current level and trace
  status, plus an estimated log footprint scanned (read-only) from the newest
  up to 32 `*.dlt` files under `/log_data/dltlog`. No offline logs prints
  "unavailable (no offline logs)" instead of guessing. Dynamic options JSON is
  bounded and valid, with UTF-8-safe object truncation and a
  `__truncated__` marker when the context list overflows (2026-12-22 host
  tests).
- Package install/remove adds or removes only the package-owned descriptor
  file; no host file is patched.

Car evidence is pending. The manager plan/apply path is exercised by
`packages/common/test_tweaks_platform_plan.py`.

Combined Mode C research-VM run `1797375290091977976` PASS verified
the real vendor DLT tools and `tweaks-core` controls alongside the earlier
WIP debloat experiment in one disposable VM boot; the debloat target hash was
unchanged across that DLT run. Related research notes/tools live on the
alternate experiment branch, not in this package tree.
