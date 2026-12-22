# Networking SSH component (`networking-ssh`) — schema 2

**Status: WIP / offline-validated only — not car-validated.** The package is
built by its own `scripts/build_bundle.sh`; see
`docs/38-installation-and-migration.md` for the manager-first
installation/migration flow.

Additive provider component for the Networking host (`ui.host.network@1`).

- package id: `networking-ssh` (lineage `scourge.networking-ssh`, version `0.1.0`)
- no daemon, no services, no data directory, no Home Screen tile
- requires `ui.host.network@1` and `wifi.radio@1` (the monolithic `wifi` core
  remains the sole owner of the radio, firewall, SSH/dropbear and `/rw_data/wifi`)
- installs only `HomeScreen/scourge-packages/networking-ssh/Page.qml`
- the page polls the wifi core's status file/read-only endpoints and posts the
  existing `/ssh` and `/ssh/import` control paths on loopback via `ports.json`
- it imports the current wifi package's installed `WifiSwitch.qml` /
  `WifiButton.qml` helpers at `component/scourge-packages/wifi`; `wifi.radio@1`
  does not version that helper layout, so the 0.9.0 core is the tested peer
- the SSH account is resolved from `/etc/passwd` by the `/rw_data/wifi/home`
  home field (fallback `wifi`), so `wifi` and owner-build `ioniq` cores both
  display the right login name

Installing or updating this component does not stop `wifi-daemon`, CarPlay or
SSH; the package declares `services: []`. Its only system change is the
manager-owned `home-ui-refresh` so a new install/update is picked up without a
head-unit reboot.

The Networking host's reviewed fixed map prefers this component when installed
and re-queries `/packages` on each open, falling back to the embedded `wifi`
section on the next open after removal (removal does not itself restart
AppHomeScreen). Migration is additive and reversible. Bundle:

```sh
sh packages/networking-ssh/scripts/build_bundle.sh
```
