# Wifi1b

Wifi1b ("WiFi build B") is the **legacy** standalone or side-by-side CarPlay
AP/client installer for the Ioniq 5 Gen5W head unit. It replaces the ConnMan
backend with the field-proven public static recipe (static `wpa_supplicant`
AP/client, own DHCP server **and client**, key-only dropbear on 2224) and
hardens the installer to address the observed install failures.

> **Lane status / deprecation:** the legacy Wifi1b installer and its
> standalone/flat/combo builders (`packages/build_flat.sh`, `compose.sh`) are
> deprecated for new installs and remain for historical build-5 maintenance,
> restore/recovery, migration prerequisites and host tests. The manager-first
> schema-2 **`wifi`** package is built from this tree under
> [`package/`](package/README.md), but it is WIP/offline-tested only; the
> migration decision matrix is in
> [`docs/38-installation-and-migration.md`](../../docs/38-installation-and-migration.md)
> §3. Legacy Wifi1b itself is WIP/offline-tested, car-pending.

This integrated version is **offline-tested, not car-validated**. It is work
in progress: do not present it as a verified fix and do not deploy it to a
vehicle without explicit owner authorization. Only historical build 5 (and
specific artifacts with their own recorded acceptance) is car-validated; a
current-tree build is build 6 WIP.

Field evidence (2026-11-17): the V23 car build demonstrated modem-owned default
routing alongside WiFi client mode and SSH through the Pi/`usb0` on port 2224.
BlueLink's remaining startup blocker was an unreadable vendor navigation cache,
not a reason to reset provisioning or keys. See the
[BlueLink guide](../../docs/bluelink/architecture-and-diagnostics.md) and
[postmortem](../../docs/bluelink/postmortem-2026-11-mof-cache.md).
This is partial feature validation, not validation of all modes or of the
combined tree with subsequent log-retention changes. Inbound remote commands,
explicit navigation search, and post-repair reboot persistence remain pending.

- Works standalone on the canonical Battery/Tweaks/Reboot base; no WiFi app
  reinstall and no migration stage
- Also works beside an existing WiFi app and does not modify WiFi's page,
  tile, service, config or status
- Separate paths: `/rw_data/wifi1b`
- Separate service: `wifi1b-daemon.service`
- Separate HTTP port: `8093`
- Separate SSH: `wifi1b@<ip> -p 2224` (UID 0, key-only, bind-all)
- Separate QML: `Wifi1bPage` / `Wifi1bTile` (additive patcher preserves WiFi,
  Battery, Tweaks and Reboot)
- Installer preflight stops only its own radio daemons; no manual WiFi Off
  step is needed
- Installer: no SMACK readback gate; verified inode-preserving I/O,
  non-fatal import, systemd preferred with single-instance fallback
- Daemon starts idle; importing credentials never activates anything
- Restore puts back the original shared QML and the original
  service file/enabled/active state from the install transaction
- V22+ BlueLink-safe client routing: while `rmnet_usb0`/`rmnet_usb1` has an
  IPv4 address, no WiFi default route is installed. WiFi remains an SSH-only
  link; the V21 stale `route replace default via wlan0` is removed on client
  start. A 30 s audit restores/removes the bounded proto-66 fallback as the
  modem data state changes; routes on other interfaces are never touched.
- V22+ Orange Pi USB-SSH: the ECM link is `usb0` at `10.55.0.2/24` with no
  default route. The generated udev rule and helper follow the configured
  Wifi1b SSH port, and dropbear stays available over `usb0` when WiFi is Off.
  The watchdog also ensures the listener whenever `usb0` is present, even
  while WiFi is unassociated or failed, so startup no longer depends on a
  manual key import. The SSH worker does not reserve `wlan0`, so a foreign or
  OEM radio owner cannot block the USB listener. ConnMan is kept off `usb0`
  so it cannot overwrite the static link.
- `client_route_policy=modem_safe` is the default; `fallback` is available in
  `config.conf` for owners who need a WiFi default while the modem is up.
- The ConnMan drop-in accepts the exact known V21 file for an over-the-top
  upgrade; unknown owner overrides are still refused.

The `wifi1b` account is a deliberate product default with UID 0, not a hidden
credential. Owner keys already present in `/rw_data/wifi1b` are preserved
unless a replacement `authorized_keys` is supplied. Treat the stick and its
backups as private.

This legacy tree is the canonical source for the frozen Wifi1b installer and
the input to the WIP schema-2 [`wifi` package](package/README.md). See
[V8 integration](../wifi/docs/V8-WIFI1B.md) for validation and limitations.

Build and verify (legacy lane; prerequisites:
`SCOURGE_DROPBEAR=<owner-supplied static dropbearmulti>`):

```sh
# from repo root
SCOURGE_DROPBEAR=<dropbearmulti> make -C packages/wifi1b test
SCOURGE_DROPBEAR=<dropbearmulti> sh packages/build_flat.sh  # DEPRECATED legacy standalone bundle
```

The default `build_flat.sh` bundle is standalone: it does **not** reinstall
WiFi and has **no** migration stage. It is deprecated for new installs and
retained for existing maintenance/recovery and tests; existing WiFi-bearing
release bundles are preserved separately. For the manager-first schema-2
package see [`package/README.md`](package/README.md) and `docs/38`.

Legacy artifacts:

- `out/wifi1b_usb.zip`
- `out/usb/` (standalone payload; requires the current canonical
  Battery/Tweaks or Battery/Tweaks/WiFi shared QML)
- Repository `out/appcombo-flat/` (standalone two-file bundle from the
  deprecated `build_flat.sh`; not for new installs)

## Updating a running daemon over SSH

For a daemon-only update of the legacy Wifi1b daemon, see
[docs/UPDATE-OVER-SSH.md](docs/UPDATE-OVER-SSH.md). This is legacy
maintenance, not a manager package install and not car-validated. The update
is staged under `/rw_data/wifi1b` and launched detached with `systemd-run` (or
`setsid`), so stopping the daemon and dropping the SSH session does not kill
the swap. The helper verifies the staged binary hash, backs up the live
binary, replaces it, waits for the listener, and rolls back on failure.
