# Reboot package (WIP)

**Status: schema-2 package + independent 8092 daemon, offline plan/apply
validated; not car-validated.**

Own adapter tile + confirmation page and an independent daemon on
`127.0.0.1:8092`. It has no settings-package dependency and reads no
settings-app state.

- package id: `reboot` (schema 2, class `app`, scope `package`)
- binary: `/app/share/scourge/packages/reboot/bin/reboot_daemon`
- unit: `/etc/systemd/system/reboot-daemon.service`
- API: `/health`, `/status`, `POST /reboot` (`X-Reboot-App: 1`)
- data: `/rw_data/reboot` (`purge_on_remove: false`)
- clean `systemctl reboot --no-block`; 20 s micom `SetETCCPUWDTReset`
  fallback, re-checking the update interlock before a hard reset

## Adapter contract

`Page.qml` and `Tile.qml` are passive adapter content: the page exposes
`qmlGeneration`, `entry`, `pageHost` and `closeRequested`; the tile exposes
`qmlGeneration` and `signal activated()`. The platform `AdapterPageHost` owns
`y=90`/`h=630`, visibility, focus, the input shield and the Home/Star/back/
foreground close hooks. There is no shared HomeScreen QML patch.

The manifest's `ui.tiles` entry carries `allow_driving: true`; the platform
host must keep this page open while moving, with the existing warning. Reboot
remains independent in both directions.

## Manifest and test

`manifest.json` is the schema-2 package manifest. It installs the daemon,
unit, page, tile and both own icons. Build the payload with
`sh scripts/build_payload.sh`; the package is exercised with the other split
providers by the shared plan/apply test under `packages/common/`. That test
builds a bundle from the manifest, plans/applies it with the real manager in a
disposable root, verifies the receipt/tile/daemon/unit, then removes the
settings packages and proves Reboot remains installed. Re-run
`python3 scripts/build_manifest.py` after any payload change; it rebuilds the
staged payload and fails if the committed manifest no longer matches.

## Not done yet

- A per-page driving warning in the platform adapter host (the manifest and
  host policy are ready; the production host lane is WIP).
- Signed release bundles, installer integration and a VM/vendor-Qt/car run.
- No car-validation claim.
