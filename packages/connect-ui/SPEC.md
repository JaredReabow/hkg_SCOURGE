# SPEC — Connect UI package (WIP)

TARGET: Ioniq 5 Gen5W_L, 260128.

- Package id `connect-ui`, schema 2, class `app`, scope `package`, lineage
  `scourge.connect-ui`.
- Version `0.1.0`; validation level `wip` (offline/contract tests only; not
  car-validated).
- Installs the passive adapter page and `ConnectPage.qml` under
  `/app/share/AppHomeScreen/qml_eco3.0/HomeScreen/scourge-packages/connect-ui/`,
  and the passive tile plus icon under
  `/app/share/AppHomeScreen/qml_eco3.0/component/scourge-packages/connect-ui/`.
- One `ui.tiles` entry (`tile_id: connect`, order 60, passive page/tile,
  `allow_driving` false). The page and tile QML declare `qmlGeneration: 1`;
  the manager registry publishes `qml_generation: 1` for the entry (the
  package manifest itself has no `qml_generation` field).
- No services, daemon, data, permissions, system changes, or relations. No
  vehicle command bridge, network/process/file access, or action dispatch.
- Host contract: plain-text read-only status/actions; `refreshRequested` is a
  signal only; the host owns clearing `refreshing`. The platform adapter owns
  `y=90`/`h=630`, visibility, focus, the input shield and foreground close
  hooks.
- `ui/contributions.json` is not applicable (no Tweaks/Network host
  contribution).
- WIP/offline-only. Real host data integration, styleguide/theme/localization,
  vendor-Qt/VM and car evidence remain later. No car-validation claim.
