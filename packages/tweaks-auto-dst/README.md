# Automatic DST package (WIP)

**Status: schema-2 manifest with embedded `ui.contributions@1`, manager-plan
validated offline; not car-validated.**

Package id `tweaks-auto-dst`. It provides one control contribution to `ui.host.tweaks@1`
and requires `tweaks.core@1`. Controls apply through the platform-owned
`tweaks-core` service; descriptors never carry URLs and no package QML or
shared HomeScreen file is loaded.

- manifest: `manifest.json` (schema 2, descriptor embedded in
  `ui.contributions`)
- packaged copy: `ui/contributions.json`
- installed descriptor:
  `/rw_data/scourge/packages/tweaks-auto-dst/ui/contributions.json`
- package data: `/rw_data/scourge/packages/tweaks-auto-dst` (`purge_on_remove: false`)
- controls: auto-dst.enabled, auto-dst.zone

`ui/zones.json` is a three-zone sample, not a full IANA/tzdata set;
the real catalog is a later payload. The host reads it from the
installed package data path and the descriptor pins its hash.

Package-specific privileged system changes and car evidence are later. The
manager plan/apply path is exercised by
`packages/common/test_tweaks_platform_plan.py`.
