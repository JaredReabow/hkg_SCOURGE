# Tweaks host (WIP)

**Status: schema-2 provider manifest + adapter QML, manager-plan/apply
validated offline; not car-validated.**

Settings host for the split Tweaks packages. The package exposes one adapter
tile and one page; the page renders standard `ui.contributions@1` delegates and
calls the docs/26 control API. It never patches shared HomeScreen QML.

- package id: `tweaks` (schema 2, class `app`, scope `package`)
- host capability: `ui.host.tweaks@1`; requires `tweaks.core@1`
- tile/page: `.../component/scourge-packages/tweaks/Tile.qml`,
  `.../HomeScreen/scourge-packages/tweaks/Page.qml`
- control endpoint: `http://127.0.0.1:8091/control/<id>`
- registry: `file:///rw_data/scourge/ui/registry/tweaks.json` (the manager
  registry writer is a later lane)
- timezone catalogs: `file:///rw_data/scourge/packages/<id>/ui/<options_file>`
- driving: the tile and all ten controls carry `allow_driving: true`; the
  owner requires Tweaks to remain adjustable while moving. Migration/install
  remains parked-gated.
- status: WIP, offline-only, not car-validated

Standard delegates: toggle, slider, select, timezone, action. The component
directory ships a `qmldir` for the fixed `ControlRow` import; no arbitrary
package QML is loaded.

```sh
sh scripts/build_payload.sh
sh tests/test_qml.sh
python3 tests/test_options_hash.py
```

The manifest is `manifest.json`; the provider plan/apply path is exercised by
`packages/common/test_tweaks_platform_plan.py`.

Regenerate the pinned manifest hashes after changing payload bytes:

```sh
python3 packages/common/test_tweaks_platform_plan.py --write-manifests
```

The host tile and all ten controls set `allow_driving: true`; the owner
explicitly wants Tweaks usable while moving. Migration/install remains
parked-gated.
