# SPEC — Tweaks host (WIP)

TARGET: Ioniq 5 Gen5W_L, 260128.

- Package id `tweaks`, schema 2, class `app`, scope `package`, lineage
  `scourge.tweaks`; provides `ui.host.tweaks@1` and requires `tweaks.core@1`.
- Installs the adapter tile/page, the fixed `ControlRow`, the five standard
  delegates, `qmldir` and both first-party icons under the package's
  `scourge-packages/tweaks/` component and HomeScreen paths.
- One `ui.tiles` entry; no `ui.contributions` of its own.
- Reads the manager-derived docs/26 registry and the installed timezone
  catalog under `/rw_data/scourge/packages/<id>/ui/`. The registry
  `state_revision` is registration-only; control writes use the core revision.
- Manager plan/apply is exercised by
  `packages/common/test_tweaks_platform_plan.py`.
- WIP/offline-only; no car-validation claim.

- The host tile and its ten controls carry `allow_driving: true`; the host
  does not park-lock the page. Migration/install remains parked-gated.
