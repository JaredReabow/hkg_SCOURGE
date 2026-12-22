# Networking package (`networking`) — schema 2

WIP/offline-validated manager-lane package that exposes the existing curated
Network host tile and page through the HomeScreen adapter registry. The
current manifest is 0.1.7; car evidence is 0.1.5/0.1.6-era (the rightmost
AirPlay tab and Pi Netbridge tab were observed on the owner car 2026-12-16).
The 0.1.7 merge restoring the AirPlay tab ordering is offline/VM-validated
only pending a car re-test. See `docs/38-installation-and-migration.md` for
the manager-first installation/migration flow.

- package id: `networking` (lineage `scourge.networking`, version `0.1.7`)
- no daemon, no services, no data directory
- provides `ui.host.network@1`
- installs the adapter tile at
  `/app/share/AppHomeScreen/qml_eco3.0/component/scourge-packages/networking/Tile.qml`
- installs the curated tab host at
  `/app/share/AppHomeScreen/qml_eco3.0/HomeScreen/scourge-packages/networking/Page.qml`
- installs `networking_icon_n.png` under the package's adapter assets

The QML source of truth remains `packages/scourge-ui/artifacts`; the build
script copies those files into a clean bundle and verifies the committed
manifest hashes before anything reaches the manager.

## Build

```sh
sh packages/networking/scripts/build_bundle.sh
```

This writes `packages/networking/out/bundle` (manifest + payload). The 0.1.7
manifest accepts the known 0.1.3/0.1.4/0.1.5/0.1.6 Page.qml prior hashes
(`any_of`) so the car installs upgrade cleanly. Apply with
the owner-approved manager flow (`scourge-pkg plan/apply` with the required
warning consents); on the current car the image-baked Tile/Page files already
exist, so the manifest pins their exact `prior` SHA-256 and adds the icon.
Applying the package publishes the `networking` tile into
`/rw_data/scourge/ui/layout.json` and `/rw_data/scourge/ui/registry.json`.

The curated page is intentionally static: it queries the manager package list
and only opens the reviewed provider catalog. A managed `airplay` package
exposes AirPlay; the monolithic `wifi` package exposes four top-level tabs
(Status, Client, CarPlay AP and SSH) through the host's embedded-section
contract. Additive component packages can override a section when installed
(`networking-ssh` is the first such component, requiring `wifi.radio@1` and
providing its own page with no services); the host re-queries `/packages` on
each open, so removing the component falls back to the monolithic section on
the next open. The Networking tile is the single Home Screen tile for
networking; the wifi package no longer registers its own tile, and the tile
artwork is the canonical `networking_icon_n.png` network icon from scourge-ui.
AirPlay follows SSH at order 60 (rightmost stock/WiFi tab); Status is the
first/default tab when WiFi sections are installed. The `netbridge` plugin adds
the fixed Pi Netbridge tab (`scourge-packages/netbridge/Page.qml`) at order 70
after AirPlay when installed; it polls/toggles the loopback Netbridge daemon
and disappears when the plugin is removed.
