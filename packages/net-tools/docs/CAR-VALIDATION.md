# net-tools car validation

**Status: not run yet. Offline-validation only (2026-12-15).**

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
