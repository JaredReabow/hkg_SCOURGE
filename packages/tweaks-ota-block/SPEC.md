# SPEC — OTA block package (WIP)

TARGET: Ioniq 5 Gen5W_L, 260128.

- Package id: `tweaks-ota-block` (schema 2, class `mod`, scope `system`).
- Contribution host: `ui.host.tweaks@1`; backend: `tweaks.core@1` on 8091.
- Descriptor is embedded in `manifest.json["ui"]["contributions"]`; the
  packaged copy is `ui/contributions.json`.
- Payload installs the descriptor under
  `/rw_data/scourge/packages/tweaks-ota-block/ui/`; the only `data[]` entry is that
  package-owned directory with `purge_on_remove: false`.
- Controls: ota-block.enabled.
- WIP/offline-only. No privileged system changes or car evidence yet.
