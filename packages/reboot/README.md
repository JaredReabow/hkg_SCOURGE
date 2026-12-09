# Reboot package (TS5 WIP)

**Status: independent scaffold, offline-only, not car-validated.**

Own adapter tile + confirmation page and an independent daemon on
`127.0.0.1:8092`. It has no dependency on the settings app and reads none of its state.

- binary: `/rw_data/reboot/reboot_daemon`
- unit: `reboot-daemon.service`
- API: `/health`, `/status`, `POST /reboot` (`X-Reboot-App: 1`)
- clean `systemctl reboot --no-block`; 20 s micom `SetETCCPUWDTReset`
  fallback if the clean path does not take effect
- the fallback re-checks for a running firmware update and withholds the
  hard reset if one started during the reboot window
- status is the package's own schema: `state` (`idle`/`rebooting`/`error`),
  `message`, `error`, `wdt_ms`, `wdt_sent`, `wdt_ok`

## Adapter contract

`Page.qml` and `Tile.qml` are passive adapter content: the page exposes
`qmlGeneration`, `entry`, `pageHost` and `closeRequested`; the tile exposes
`qmlGeneration` and `signal activated()`. The platform `AdapterPageHost` owns
`y=90`/`h=630`, visibility, focus, the input shield and the Home/Star/back/
foreground close hooks. There is no shared HomeScreen QML patch.

Assets stage under `payload/assets/reboot/`; the tile references the installed
path `/app/share/AppHomeScreen/reboot/reboot_icon_n.png`.

## Not done yet

- Installer, managed schema-2 manifest and receipt/embedding.
- A per-page driving exception. The current adapter closes pages while
  driving (`drivingRestricted`), so the legacy "usable while driving with a
  warning" behavior is **not implemented** here.
- Full Home/Star parity is delegated to the adapter host and is not
  independently proven yet.
- Car evidence. No car-validation claim.

Build: `sh scripts/build_payload.sh`. Tests: `sh tests/test_reboot.sh`
(adapter/independence source checks + daemon CSRF, Origin, clean command,
watchdog and update-interlock tests).
