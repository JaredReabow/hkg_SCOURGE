# net-tools car validation

**Status: PASS on 2026-12-15 for install, SFTP, modern/legacy SCP and wget;
see Result at the bottom. The ro-remount restore bug found in that run is
fixed offline and needs one re-run on the next car session; uninstall was not
run on the car.** This is the legacy live-installer validation record; the
route is deprecated for new installs (see
`docs/38-installation-and-migration.md`). The commands are retained for
existing installs, rollback/uninstall checks and evidence review.

Preconditions: the car is parked and off-road, the wifi core (0.9.0) is
healthy, the key-only SSH listener answers on 2225, and
`scourge-pkg verify wifi networking networking-ssh` is clean.

## Stage and install (no reboot, no service restart)

On the desktop:

```sh
sh packages/net-tools/scripts/build_tools.sh
sh packages/net-tools/scripts/build_payload.sh
( cd packages/net-tools/out/payload && find . -print | cpio -o -H newc ) | \
  ssh <ssh-user>@<head-unit-ip> \
    'rm -rf /tmp/net-tools && mkdir -p /tmp/net-tools && cd /tmp/net-tools && cpio -id'
```

The unit's BusyBox has cpio extraction but no tar, so the payload is streamed
as a cpio archive and never needs a file on the car before extraction.

On the car, as root:

```sh
sh /tmp/net-tools/install.sh
```

The installer must print `payload hash gate` success, the installed paths and
`no service was started, stopped or restarted`. It must refuse if any target
already has unexpected bytes.

## Immediately after install

```sh
command -v scp sftp wget dbclient
ls -l /usr/bin/scp /usr/bin/sftp /usr/bin/wget /usr/bin/dbclient /usr/libexec/sftp-server
getfattr -d -m - /usr/bin/scp /usr/libexec/sftp-server
scp 2>&1 | head -3          # dropbear scp usage, not "not found"
sftp -h 2>&1 | head -2      # OpenSSH sftp usage
wget --version | head -2    # GNU Wget 1.24.5
systemctl is-active wifi-daemon
tr ',' '\n' < /rw_data/wifi/status.json | grep -E '"(mode|ap_active|ssh_active|ssh_port)"'
```

`wifi-daemon` must stay active, the CarPlay AP and SSH 2225 must stay up, and
the Networking tile must not change. The installer never calls systemctl.

## Incoming (laptop -> car)

```sh
sftp -P 2225 <ssh-user>@<head-unit-ip>       # subsystem sftp -> /usr/libexec/sftp-server
# inside: pwd, ls, get a small file
scp -O somefile <ssh-user>@<head-unit-ip>:/rw_data/   # legacy scp -> dropbear scp applet
scp  somefile <ssh-user>@<head-unit-ip>:/rw_data/     # modern scp -> sftp subsystem
```

Both directions must work without a new password or account. If `sftp`
reports `subsystem request failed`, dropbear did not exec
`/usr/libexec/sftp-server`: check the wrapper's SMACK label, mode and
`getfattr` output.

## Outgoing and HTTPS

```sh
wget -O /tmp/example.html https://example.com/        # succeeds, 200
wget -O /dev/null https://expired.badssl.com/         # must FAIL cert check
scp /tmp/example.html <user>@<desktop>:/tmp/          # if the car has a key
sftp <user>@<desktop>                                 # packaged ssh transport
```

Record the failure text for `expired.badssl.com`; a 200 there is a security
regression, not a pass.

## Update / removal (optional, same session)

```sh
sh /tmp/net-tools/install.sh     # idempotent re-run
sh /tmp/net-tools/uninstall.sh   # removes only recorded, unchanged files
command -v scp sftp wget || true
systemctl is-active wifi-daemon
```

Removal must leave the wifi daemon, AP and SSH listener untouched. Tamper with
a copied wrapper first if you want to see the refusal path; restore it before
the real uninstall.

## Evidence to record

- install/uninstall output (hash gate, destinations, refusals)
- `command -v` + `--version` output
- incoming `sftp`/`scp -O`/modern `scp` results
- `wget` good-cert and expired-cert exit codes
- `wifi-daemon` state and `status.json` before/after
- SMACK labels of `/usr/bin/scp` and `/usr/libexec/sftp-server`

## Result — 2026-12-15 (owner car, firmware 260128)

- Stage: cpio bootstrap from the desktop; `sha256sum -c sha256sums` OK.
- Install: `payload hash gate: OK`; wrote `/usr/bin/{scp,dbclient,sftp,wget}`,
  `/usr/libexec/sftp-server`, and `/app/share/scourge/packages/net-tools/`;
  no service was started, stopped or restarted.
- Commands: `command -v` found all five; `scp` printed dropbear usage,
  `sftp -h` OpenSSH usage, `wget --version` GNU Wget 1.24.5.
- SMACK: `getfattr` reported `security.SMACK64="_"` on `/usr/bin/scp`,
  `/usr/libexec/sftp-server`, and `/app/.../bin/ssh`.
- Incoming: `sftp` batch (`pwd` → `/rw_data/wifi/home`, put/get round-trip)
  OK; modern `scp` up/down rc=0; legacy `scp -O` up/down rc=0; all 52-byte
  payloads compared equal.
- Outgoing/HTTPS: against a temporary Pi HTTP/HTTPS server at `10.55.0.1`,
  plain HTTP fetched 28 bytes rc=0; HTTPS with the test CA fetched 28 bytes
  rc=0; default-CA HTTPS rejected the self-signed certificate rc=5
  (`Self-signed certificate encountered`). Public-internet HTTPS was not
  reached on the car during this round (cellular route stalled example.com);
  the Pi-local server isolated the tool itself.
- Services/network: `wifi-daemon` active, `mode=carplay`, `ap_active=true`,
  `ssh_active=true`, `ssh_port=2225` unchanged.
- Root mount: the first install's EXIT cleanup failed with `mount: / is busy`
  because it redirected the remount's output to the rootfs `install.log`; the
  command itself held the filesystem open. `/` was restored manually with
  `mount -o remount,ro /`. The cleanup now uses `>/dev/null 2>&1` and retries
  with `sync` (host regression test added); a post-fix car re-run is pending.
- Uninstall: not run on the car (fake-root simulation only).
