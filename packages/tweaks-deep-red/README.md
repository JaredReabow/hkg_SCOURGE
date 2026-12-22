# Deep red package (WIP)

**Status: schema-2 manifest with embedded `ui.contributions@1`, manager-plan
validated offline; not car-validated.**

Package id `tweaks-deep-red`. It provides one control contribution to `ui.host.tweaks@1`
and requires `tweaks.core@1`. Controls apply through the platform-owned
`tweaks-core` service; descriptors never carry URLs and no package QML or
shared HomeScreen file is loaded.

- manifest: `manifest.json` (schema 2, descriptor embedded in
  `ui.contributions`)
- packaged copy: `ui/contributions.json`
- installed descriptor:
  `/rw_data/scourge/packages/tweaks-deep-red/ui/contributions.json`
- package data: `/rw_data/scourge/packages/tweaks-deep-red` (`purge_on_remove: false`)
- controls: deep-red.enabled

Package-specific privileged system changes and car evidence are later. The
manager plan/apply path is exercised by
`packages/common/test_tweaks_platform_plan.py`.
