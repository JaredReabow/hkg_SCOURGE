# Pi Netbridge package (`netbridge`) — schema 2

**Status: WIP — offline/offline-Qt validated and partially car-validated.
The 0.1.1 Page.qml hotfix (HTTP port default 8097) and the 0.1.3 daemon
(dangling `/etc/resolv.conf -> /tmp/resolv.conf` symlink resolution,
managed-backup cleanup, BUILD_ID) were applied on the owner car 2026-12-16.
After a full car reboot the daemon reports build 0.1.3, `service_mode=pi`,
usb0 up, the Pi route active and DNS `10.55.0.1/1.1.1.1/8.8.8.8`; removing
`/tmp/resolv.conf` and restarting the daemon recreated it through the
dangling symlink and `nslookup` resolved via 10.55.0.1. The installed
Networking tab was opened on the car and visually showed Active/Enabled,
`usb0 up`, `Pi reachable: yes`, the DNS list and mounted USB storage (no
"Service unavailable"). 0.1.4 hardens `restore_resolv()` so a stale managed
backup can never delete a live non-managed resolv.conf, distinguishes ENOENT
from read errors, makes symlink loops/over-long chains fail safely instead of
overwriting a link, and refuses to clobber a newer unmanaged resolv.conf while
keeping the backup; 0.1.4 car deployment and the live toggle check remain
pending.** The standalone `tools/pi-gadget` Pi/recovery/routing lane is
separately recorded in `docs/34-pi-usb-gadget.md` and retained for manual
fallback/recovery. See `docs/38-installation-and-migration.md` for the
manager-first installation/migration flow.

Provider plugin for the Networking app (`ui.host.network@1`):

- package id `netbridge` (lineage `scourge.netbridge`, version `0.1.4`)
- installs the Pi Netbridge page at
  `/app/share/AppHomeScreen/qml_eco3.0/HomeScreen/scourge-packages/netbridge/Page.qml`
- installs the loopback-only daemon `netbridge-daemon.service` on
  `127.0.0.1:8097`, binary
  `/app/share/scourge/packages/netbridge/bin/netbridge_daemon`
- owns data under `/rw_data/netbridge` (`config.conf`, `ports.json`,
  `status.json`, `daemon.log`)
- requires `ui.host.network@1`; no tile of its own (the Networking tile is the
  single networking tile)
- no Micom permissions, no reboot required

## Behaviour

The daemon reconciles the car-side route and DNS every 2 s; the `restore_resolv()`
path distinguishes ENOENT from read errors, keeps a live target that is still
byte-identical to what netbridge wrote (`# Managed by netbridge…` or the exact
wanted text) as its own, and refuses to clobber a newer unmanaged
resolv.conf (keeping the backup and reporting a conflict):

- when **enabled** and the Pi USB link is present/reachable (`usb0`,
  `10.55.0.0/24`, ping to `10.55.0.1`):
  - keeps the cellular default as a metric-400 fallback;
  - sets `default via 10.55.0.1 dev usb0 metric 0`;
  - writes `/etc/resolv.conf` to `10.55.0.1`, `1.1.1.1`, `8.8.8.8`;
  - leaves all more-specific cellular/BlueLink host routes untouched.
- when **disabled** or the Pi link is missing/unreachable:
  - restores the cellular metric-0 default;
  - restores the pre-managed resolv.conf from the per-boot backup, or keeps a
    newer unmanaged live file and reports the conflict rather than overwriting
    it.
- stopping the daemon cleanly also restores the cellular default and DNS.

The QML page polls `GET /status` (with a `/rw_data/netbridge/status.json`
fallback) and toggles the feature with
`POST /config?enabled=0|1` plus the `X-Netbridge-App: 1` header (Origin headers
are rejected). The Networking host's reviewed catalog is updated with the
fixed `Pi Netbridge` tab entry; the host re-queries `/packages` on open.

The standalone `/rw_data/pi-gadget/opi-car-net` service from the earlier
runbook is superseded by this package; stop/disable it before installing
`netbridge` so two reconcilers do not compete.

## Build, test, deploy

```sh
make -C packages/netbridge test                 # offline daemon + manifest + Qt page
sh packages/netbridge/tests/test_page_qml.sh    # direct Qt page test
sh packages/netbridge/scripts/build_bundle.sh
# For a car that already has netbridge 0.1.0 installed:
sh packages/netbridge/scripts/build_bundle.sh --upgrade-0.1.0
# For a car with netbridge 0.1.1/0.1.2/0.1.3 installed:
sh packages/netbridge/scripts/build_bundle.sh --upgrade-0.1.1
sh packages/netbridge/scripts/build_bundle.sh --upgrade-0.1.2
sh packages/netbridge/scripts/build_bundle.sh --upgrade-0.1.3
```

The committed `manifest.json` is the fresh-install variant (`prior: absent`
for every file). The bundle is written to `packages/netbridge/out/bundle/netbridge`;
`--upgrade-0.1.X` patches only the generated bundle manifest with the exact
prior hashes for that deployed version (daemon, unit, and `Page.qml`).

Deploy it through the manager-first flow in
`docs/38-installation-and-migration.md` §1/§2.4 and the car runbook
`docs/33-car-validation-runbook.md` (use the matching `--upgrade-0.1.X`
bundle when upgrading the car). The car must be parked and off-road with a
fresh vehicle state; a car plan with `trust: unsigned` is a stop, never
substitute unsigned devloop consent flags on a car, and supported car runs
require the signed release bundle set and provisioned trust.

Historical owner-car note: the manager apply replaced the daemon binary
without restarting an already running `netbridge-daemon`. After an approved
upgrade, restart the unit and verify `/status` reports the new `build` before
relying on it.

The normal `home-ui-refresh` system change reloads the Networking host; on the
current car the provider page must be installed before the updated Networking
host can open its catalogued `../netbridge/Page.qml`.
