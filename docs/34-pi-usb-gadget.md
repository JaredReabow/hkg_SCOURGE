# 34 — Orange Pi USB gadget: network, SSH and recovery volume

TARGET: Ioniq 5 Gen5W_L (Linux), firmware 260128 (EU). Pi: Orange Pi Zero 2W
(Armbian trixie, aarch64) in USB peripheral mode.

**Status: WIP — offline-validated and partially car-validated; see the
validation table below.** The Pi gadget (ECM + mass storage), the empty exFAT
recovery volume, the recovery smoke payload, and Pi-default outbound networking
with DNS have been exercised on the car. The three-function ACM variant fell
back to ECM + mass storage on this UDC (MUSB endpoint limit). BlueLink
technical health checks passed and the owner confirmed BlueLink works. A
persistence check across a car reboot and the visual empty-volume check remain
pending. Do not describe those as finished until the table records them.

This document covers the Orange Pi Zero 2W USB gadget, recovery volume and
manual routing/DNS helpers. For manager-first package installation and
migration (including the `netbridge` package), see
`docs/38-installation-and-migration.md`; this runbook remains the reference
for the Pi gadget/provisioning and rollback tooling.

## What this provides

The Pi presents one composite USB device to the head unit with:

| Function | USB role | Car-side view |
|---|---|---|
| `ecm.usb0` | CDC ECM Ethernet | `usb0`, car `10.55.0.2/24`, Pi `10.55.0.1/24` |
| `acm.usb0` | CDC ACM serial console | optional serial port; not needed for SSH |
| `mass_storage.usb0` | USB mass storage | normally an empty 64 MiB MBR/exFAT volume |

`ecm.usb0` carries the existing USB-SSH lane (`ssh -p 2225 ioniq@10.55.0.2`)
and is also the single network adapter intended to provide outbound access
through the Pi. `acm.usb0` is optional: if the MUSB controller lacks endpoints
for all three functions, the gadget drops ACM and keeps ECM + mass storage;
USB-SSH is unaffected. On the tested Orange Pi Zero 2W, `net+serial+storage`
hit the endpoint limit and automatically fell back to `net+storage`, so the
default config uses `net+storage`.

The Pi's management path is its own Wi-Fi/Tailscale connection, independent
of the car USB link. The car USB link stays at `10.55.0.0/24`; do not move it
onto the Pi's Wi-Fi LAN.

## Files

- `tools/pi-gadget/install.sh` — idempotent Pi installer (backups, config
  templates, systemd units, image creation).
- `tools/pi-gadget/opi-usb-gadget` — configfs composite gadget builder with
  `net+serial+storage`, `net+storage`, `net+serial`, `net`, `net-rndis` and
  `serial` modes.
- `tools/pi-gadget/opi_recovery.py` — installed as `opi-recovery`; builds and
  switches the recovery image.
- `tools/pi-gadget/opi-usb-net` — bridge-or-NAT control; on Wi-Fi it selects
  NAT for `usb0` (`10.55.0.0/24`, dnsmasq, nftables masquerade).
- `tools/pi-gadget/opi-usb-mode`, `opi-status` — mode switch and status.
- `tools/pi-gadget/opi-car-net` — car-side default route, DNS and cellular
  fallback helper (`apply`, `restore`, `status`, `watch`).
- `tools/pi-gadget/install-car.sh` and
  `tools/pi-gadget/car-systemd/opi-car-net.service` — install the persistent
  car-side watcher unit.
- Config/network/systemd templates in `tools/pi-gadget/`.
- `tools/vm/tests/test_pi_gadget.py` — offline tests.

## Provisioning on the Pi

Prerequisites on the Pi (`wlan0` configured with a local Wi-Fi network is
outside this repo; keep credentials local):

```sh
sudo apt-get update
sudo apt-get install -y exfatprogs dnsmasq nftables util-linux
sudo modprobe exfat
```

Copy `tools/pi-gadget/` to the Pi, then install:

```sh
sudo sh tools/pi-gadget/install.sh --force-config
sudo reboot
```

`--force-config` backs up existing files to
`/var/backups/opi-gadget/<UTC-stamp>/` before replacing them. Without it,
existing config files are left alone and the repo versions are written as
`*.dist` for inspection. `install.sh` does not restart the gadget unless
`--activate` is given; on a live head-unit link a restart re-enumerates USB
and briefly drops SSH and the car network. Plan for that. `opi-usb-gadget.service`
runs `opi-recovery ensure-empty` before binding, so the 64 MiB empty image is
created if missing.

Verify on the Pi:

```sh
opi-status
cat /sys/kernel/config/usb_gadget/opi/UDC
ls /sys/kernel/config/usb_gadget/opi/functions
journalctl -u opi-usb-gadget -b
```

Expected with the default `net+storage` config: `UDC=musb-hdrc.4.auto`,
functions `ecm.usb0` and `mass_storage.usb0`. The optional
`net+serial+storage` mode adds `acm.usb0`; on the tested UDC it hits the
endpoint limit and the script logs the fallback to `net+storage`. Check
`systemctl status opi-usb-gadget.service` and `opi-recovery status` before
debugging the car.

## Recovery mass-storage volume

The LUN backing file is an MBR-partitioned disk image: 64 MiB total, one
partition starting at sector 2048 (1 MiB), partition type `07`, formatted
exFAT with label `SCOURGE_REC`. Statistics:

- 64 MiB total; usable partition is 66,060,288 bytes (63 MiB).
- MBR is required: the earlier emergency attempt with a partitionless
  filesystem was not picked up by the head unit; an MBR-partitioned FAT16
  image was mounted and its `run_stuff.sh` ran. exFAT is the requested
  filesystem and the car's Tuxera driver mounts exFAT as `texfat` (docs/06).
- `/var/lib/opi-gadget/recovery-empty.img` is presented at boot and after
  `disarm`; it contains no files.
- `/var/lib/opi-gadget/payload.img` is only built and attached by an explicit
  `arm`. Files and the image are root-only.

Commands on the Pi:

```sh
opi-recovery status
opi-recovery arm /path/to/payload-dir
opi-recovery disarm --collect /tmp/recovery-out --forget
opi-recovery rebind
```

`payload-dir` must contain a regular `run_stuff.sh` at its root. Symlinks and
non-regular entries are rejected; payloads above the usable image size are
refused. `arm` builds a fresh MBR/exFAT image and writes its path to
`lun.0/file`. `f_mass_storage` returns `EBUSY` for `lun.0/file` while the
host has the current medium open; `opi-recovery` catches that and cycles the
UDC (briefly disconnecting all functions). `--rebind` forces the cycle
explicitly. `disarm --collect DIR` returns the LUN to the empty image, then
mounts the payload image read-only on the Pi and copies its files to `DIR`;
`--forget` deletes `payload.img` afterward. The car may add its own files
to any mounted volume (observed: `tweaks_failures.log` and a log-dump
directory); that is car behavior, not the empty image's contents.

The head unit's failsafe loader scans mounted volumes and raw `/dev/sd?1`
every 8 s, runs a changed `run_stuff.sh` as root and writes results back to
`USB_DIR`. Its md5 gate means an unchanged script is not run twice; change
the script (or reboot) to re-run. After collecting, return to the empty volume
with `disarm` before leaving the Pi unattended.

**Safety:** this volume is a root-level `run_stuff.sh` entry point (docs/06,
docs/12). Keep the default empty, arm only explicitly from the Pi/owner, and
never serve an untested payload as finished. `opi-recovery ensure-empty`
creates a missing or wrong-size image; `init --force` refuses while the gadget
is using the empty image, so stop `opi-usb-gadget.service` first.

## Pi-side network for outbound access

NAT is the fixed default (`/etc/opi-usb-net.conf`: `AUTO=0`, `MODE=nat`) so
`usb0` keeps `10.55.0.1/24` for Pi-default routing and Pi-primary DNS even
when a wired uplink has link. Bridge mode is opt-in (`AUTO=1` or
`opi-usb-net bridge`). In NAT mode:

- `usb0` has `10.55.0.1/24` (`/etc/systemd/network/20-opi-usb0.network`).
- dnsmasq listens on `usb0`, serves DHCP `10.55.0.10-100`, and advertises
  `10.55.0.1` as gateway and DNS (`/etc/dnsmasq.d/opi-usb.conf`).
- `net.ipv4.ip_forward=1` (`/etc/sysctl.d/90-opi.conf`).
- nftables table `ip opi_nat` masquerades `usb0` to `wlan0` and reverse
  (`/etc/nftables-opi-nat.conf`).
- `opi-usb-net-auto.timer` re-checks the mode every 15 s; `dnsmasq.service`
  is enabled by the installer.

Verify the Pi side:

```sh
opi-status
cat /proc/sys/net/ipv4/ip_forward          # 1
systemctl is-active dnsmasq
nft list table ip opi_nat
ip route                                         # default via wlan0
ss -lunp | grep ':53'                            # 10.55.0.1:53 / usb0
```

From another host on the Pi's Wi-Fi LAN, the Pi's own `curl` must work before
testing from the car. On the car, reaching `10.55.0.1` proves only the USB
link; forwarding/NAT and DNS must be tested end to end.

## Car-side routing and DNS

The car starts with `usb0` at `10.55.0.2/24`, no USB default route, and
Connection Manager's DNS file. `opi-car-net` makes the Pi the preferred path
while preserving cellular and BlueLink routes:

- `watch` runs every 2 s via `/etc/systemd/system/opi-car-net.service`
  (script installed at `/rw_data/pi-gadget/opi-car-net`).
- While `usb0` has its `10.55.0.0/24` route and `ping 10.55.0.1` succeeds:
  - adds the cellular default as a fallback at metric 400 (if needed);
  - replaces the metric-0 default with `default via 10.55.0.1 dev usb0`;
  - writes `/etc/resolv.conf`/`/tmp/resolv.conf` with `nameserver 10.55.0.1`,
    `1.1.1.1`, `8.8.8.8` after recording the absent-or-present original
    atomically under `/run/opi-car-net.resolv.orig.state` while preserving the
    original symlink target. An unreadable existing target is refused rather
    than overwritten.
- All non-default routes are left untouched, including the cellular-specific
  host routes on `rmnet_usb0` / `rmnet_usb1` (BlueLink/DNS paths) observed on
  the car. They remain more-specific than the Pi default.
- If the Pi link disappears or stops answering, the watcher removes the Pi
  default, restores the cellular metric-0 default, and restores the original
  DNS file (or removes only its own marked file when the original was absent).
  A live file that is no longer opi-car-net-managed is left in place/conflict-
  reported instead of clobbered, and a failed removal keeps the state file for
  retry. On reboot, the ro rootfs unit starts the watcher again and the same
  reconciliation runs.
- A periodic `wifi-daemon` USB0 helper may delete a default route on `usb0`;
  the watcher's 2 s reconcile is what keeps the Pi default in place.

Install on the head unit (root; briefly remounts `/` rw, restores ro, backs up
an existing unit under `/rw_data/pi-gadget/backup/`):

```sh
# copy tools/pi-gadget/ to the car, e.g. /tmp/pi-gadget, then:
sudo sh /tmp/pi-gadget/install-car.sh
/rw_data/pi-gadget/opi-car-net status
```

Manual operations: `/rw_data/pi-gadget/opi-car-net apply` (one shot),
`... restore` (removes Pi routing/DNS), `... status`, and
`install-car.sh --uninstall` (stops/removes the unit and restores routes/DNS;
leaves the script on `/rw_data/pi-gadget/`). Stop the service before a manual
`restore`, otherwise its 2 s loop will reapply while the Pi is reachable.
The systemd unit lives on the ro rootfs and may need reinstalling after a
firmware update; `/rw_data/pi-gadget/opi-car-net` persists.

Before changing the car, record `ip route`, `/tmp/resolv.conf`, and BlueLink
health. After the change verify `wget https://example.com`, `nslookup`/resolver
queries through `10.55.0.1`, `1.1.1.1` and `8.8.8.8`, a host on the Pi's LAN,
`ssh -p 2225 ioniq@10.55.0.2`, and the cellular host routes. BlueLink's MOF
process, worker threads, queue, and cellular connections should be checked
alongside an owner-side phone-app/navigation test; process existence alone is
not proof of a successful BlueLink transaction (docs/bluelink).

## Networking app plugin

`packages/netbridge` is the schema-2 provider plugin for the Networking app:
it installs `netbridge-daemon.service` on `127.0.0.1:8097` and
`HomeScreen/scourge-packages/netbridge/Page.qml`; the current `networking`
package is **0.1.7** (0.1.6-era car install carried the fixed catalog entry for
the `Pi Netbridge` tab). On the owner car (2026-12-16) the 0.1.1 Page.qml
(default loopback port 8097) and 0.1.3 daemon were applied and verified after
a car reboot: API/route/DNS state healthy, and the Pi Netbridge tab visually
showed Active/Enabled, `usb0 up`, Pi reachable, the DNS list and mounted USB
storage. 0.1.4 (stale managed-backup restore safety, symlink-loop/chain
refusal, ENOENT-vs-read-error distinction, and never clobbering a newer
unmanaged resolv.conf) is offline-validated; its car deploy and the live
toggle check remain pending. The `networking` 0.1.7 merge that restores the
rightmost AirPlay-tab ordering is also offline/VM-only pending a car re-test.
The package supersedes the standalone `/rw_data/pi-gadget/opi-car-net` watcher:
stop/disable that manual `opi-car-net.service` before installing `netbridge`.
For the manager-first package installation/migration flow, see
`docs/38-installation-and-migration.md`; this runbook covers the Pi gadget,
recovery volume and manual fallback tooling.

## Validation status

| Check | State | Evidence |
|---|---|---|
| Offline `tools/vm/tests/test_pi_gadget.py` | PASS | 17 tests: image/route/DNS/installer staging + shell syntax checks, including symlink preservation, unreadable-target refusal, atomic absent/present state and removal-failure retry |
| Pi gadget config scripts parse / installer staging | PASS | offline tests |
| Live Pi three-function bind | PASS with fallback | `net+serial+storage` hit MUSB endpoint limit and fell back to `net+storage`; ECM + mass storage bound, UDC configured, SSH `2225` stayed up |
| Empty exFAT recovery volume on the car | PASS | 64 MiB MBR/exFAT mounted as `/dev/sda1` at `/media/usb/...`; empty at arm before car writes |
| Recovery arm/disarm + smoke `run_stuff.sh` | PASS | smoke payload ran as root, wrote `run_stuff_result.txt`, `disarm --collect` copied it, LUN returned to empty |
| Pi NAT/DHCP + DNS from the car | PASS | car got `10.55.0.1` DNS replies and reached public HTTPS via Pi; a host on the Pi LAN (`ping` to the Pi Wi-Fi address) reachable |
| Car outbound via Pi (route + DNS) | PASS | `opi-car-net` service active; Pi default + cellular metric-400 fallback; `wget https://example.com` HTTP 200; default DNS `10.55.0.1`; fallbacks `1.1.1.1`/`8.8.8.8` resolve |
| BlueLink technical health with Pi default | PASS (technical + owner) | `mof.service` active, 11 MOF threads, mqueue empty, 11 cellular host routes preserved, `connman`/`ofono` active; owner confirmed BlueLink works |
| Persistence across car reboot | WIP | not rebooted during validation |
| Empty volume does not trigger update UI | WIP | volume mounts cleanly; visual UI/update-prompt check pending owner |

The `netbridge` package supersedes the manual watcher. For current package
installation/migration see `docs/38-installation-and-migration.md`; the
rollback steps below remain the manual fallback.

## Rollback

1. Car: `sudo sh /tmp/pi-gadget/install-car.sh --uninstall` (or stop
   `opi-car-net.service`, then run `/rw_data/pi-gadget/opi-car-net restore`)
   to restore the cellular default and original DNS; verify `ip route` and
   `/etc/resolv.conf`/`/tmp/resolv.conf`. If restore reports a DNS conflict
   (a live file not managed by opi-car-net), leave that file and the saved
   state in place and resolve it deliberately; a failed removal keeps the
   state file for retry.
2. Pi: restore backed-up scripts/configs from
   `/var/backups/opi-gadget/<stamp>/` (or run `opi-usb-mode net+serial` to
   drop mass storage from the gadget).
3. `sudo systemctl daemon-reload` and restart `opi-usb-gadget.service` and
   `opi-usb-net-auto.service`; this re-enumerates USB.
4. Remove `/var/lib/opi-gadget` only if reverting the recovery feature
   entirely. Existing Tailscale/SSH management of the Pi is unaffected by
   gadget rollback because it rides `wlan0`, not `usb0`.
