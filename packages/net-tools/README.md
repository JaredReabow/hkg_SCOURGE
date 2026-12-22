# Network tools (`net-tools`) — legacy live installer

**Status: car-validated 2026-12-15 on the owner's Gen5W_L 260128 for install,
SFTP, modern and legacy SCP, and HTTP/HTTPS wget with CA rejection. The
read-only-remount retry fix made after that run is offline-validated only and
will be re-confirmed on the next car session; uninstall was exercised in a
fake root, not on the car.**

**Legacy install route (deprecated for new installs).** `net-tools` remains a
legacy live installer, not a schema-2 manager package; use
`docs/38-installation-and-migration.md` for current installation/migration.
The install path below is retained for existing installs, diagnosis and the
documented uninstall/rollback; keep its hash gate and SMACK checks intact.

Adds `scp`, `sftp` and `wget` to the head unit without adding a daemon, a
listener, an account or a service. The wifi core keeps sole ownership of the
radio, dropbear, the key-only SSH account and `/rw_data/wifi`; this package
only exposes commands and rides the existing SSH listener.

## Why this is not a schema-2 manager package

The manager deliberately limits a schema-2 package's `files` to package-owned
namespaces (`/app/share/scourge/packages/<id>/`, its adapter trees,
`/rw_data/<id>/` or its own unit). It has no system-change kind that creates an
executable in `/usr/bin` or `/usr/libexec`, and Linux command lookup plus
dropbear's hard-coded `SFTPSERVER_PATH=/usr/libexec/sftp-server` need exactly
those paths. This was confirmed against `transaction.rs`'s
`is_package_owned_destination()` and by a fake-root `scourge-pkg plan`, which
fails with `scope package … may not write /usr/bin/scp`.

A manager install therefore needs a reviewed platform capability (for example
a hash-pinned, `scope: system` "system executable" change with rollback and
SMACK readback). Until that exists, this package uses the project's legacy
live-installer lane: one script, hash-gated, no service action. All files are
still first-party except the fetched upstream binaries recorded in `NOTICE`.

## What it installs

| Command | Implementation | Destination |
|---|---|---|
| `scp` | dropbearmulti `scp` applet from the installed wifi core | `/usr/bin/scp` (wrapper) |
| `dbclient` | dropbearmulti `dbclient`, the transport `scp` execs | `/usr/bin/dbclient` (wrapper) |
| `sftp` | OpenSSH 9.7p1 static client + packaged static `ssh` transport | `/usr/bin/sftp` (wrapper) |
| sftp subsystem | OpenSSH 9.7p1 static `sftp-server` | `/usr/libexec/sftp-server` (wrapper) |
| `wget` | GNU Wget 1.24.5 static, HTTPS through OpenSSL | `/usr/bin/wget` (wrapper) |

The real binaries live under
`/app/share/scourge/packages/net-tools/bin/`; `/usr/bin` and `/usr/libexec`
contain short `exec` wrappers. The installer also writes
`/app/share/scourge/packages/net-tools/etc/wgetrc`, `NOTICE` and an
`installed.sha256` ownership record.

## Install on the car (legacy live installer — deprecated for new installs)

See `docs/38-installation-and-migration.md` for the manager-first
installation/migration flow. This standalone legacy live installer is retained
for existing installs and rollback/uninstall; the commands below are not a new
car installation route.

```sh
# on the desktop
sh packages/net-tools/scripts/build_tools.sh
sh packages/net-tools/scripts/build_payload.sh
# the unit has cpio but no tar: stream the payload into /tmp/net-tools
( cd packages/net-tools/out/payload && find . -print | cpio -o -H newc ) | \
  ssh <ssh-user>@<head-unit-ip> \
    'rm -rf /tmp/net-tools && mkdir -p /tmp/net-tools && cd /tmp/net-tools && cpio -id'
# on the car
sh /tmp/net-tools/install.sh
```

`out/net-tools-live.tar.gz` is an archival convenience for hosts with tar;
the car-side bootstrap above uses cpio because the vendor BusyBox has no tar
applet. `cpio` extraction on the unit is `[-dmvu] [-ti]`, which is all this
needs.

The installer requires root and x86_64, verifies `sha256sums` (printing
`payload hash gate: OK`), refuses to overwrite a file or follow a symlink it
does not own, remounts `/` rw only for the copies and restores the original ro
mount, and starts/stops no service. A re-run skips files whose bytes already
match and keeps at most two backup generations; an upgrade is allowed only for
files recorded in `installed.sha256`. `/tmp/net-tools/uninstall.sh` removes
exactly the recorded files and refuses if any of them changed. `sha256sums`
covers the payload files; `install.sh` itself is the verifier and is not
self-hashed, so it must come from the reviewed repo (the cpio stream is over
SSH).

`/usr/bin` and `/usr/libexec` are rootfs paths, so the installer remounts the
root filesystem briefly (the same pattern the vendor and the legacy packages
use). Nothing under `/rw_data/wifi` is touched.

## SMACK

New files first get the directory/filesystem default SMACK label. The
installer then copies `security.SMACK64` and `security.SMACK64EXEC` from the
wifi core's `/rw_data/wifi/bin/dropbearmulti` (the documented `_` daemon
reference; `scourge-shot` is the fallback), reads them back and warns on
mismatch or when no label could be copied. The five `#!/bin/sh` wrappers get
`SMACK64` only, never an ELF's `SMACK64EXEC`. The car checklist includes a
`getfattr` check on `/usr/bin/scp` and `/usr/libexec/sftp-server` because the
vendor label on those directories is not reproduced in the extracted rootfs.

## Usage

```sh
scp file.bin <ssh-user>@<head-unit-ip>:/rw_data/
scp <ssh-user>@<head-unit-ip>:/rw_data/file.bin .
sftp -P 2225 <ssh-user>@<head-unit-ip>
wget -O /tmp/page.html https://example.com/
```

Incoming transfers authenticate exactly like the existing SSH listener; the
package adds no password, user or port. Modern OpenSSH uses the SFTP subsystem
for `scp` by default; legacy `scp -O` uses the dropbear `scp` applet.

HTTPS validation stays on: `/usr/bin/wget` points `WGETRC` at `etc/wgetrc`,
which names `/etc/ssl/certs/ca-certificates.crt`, and a caller-supplied
`WGETRC` is left alone. There is no default `--no-check-certificate`.

## Build

```sh
sh packages/net-tools/scripts/build_tools.sh    # static bin/... (gitignored)
sh packages/net-tools/scripts/build_payload.sh  # out/payload + tar.gz
```

`build_tools.sh` builds OpenSSH 9.7p1 and GNU Wget 1.24.5 in an Alpine 3.20
container, verifies pinned source tarball hashes, strips the binaries and
fails unless every result is a static x86-64 ELF. Links use
`-Wl,--build-id=none`, so two clean builds from the same Alpine repo are
byte-identical (verified by building twice). `bin.sha256` pins the exact four
binaries; `build_payload.sh` refuses a rebuild that differs until the pin is
deliberately updated. It also repeats the static-link gate and writes the
payload hash list.

The OpenSSH pair is built without libedit/ncurses (basic sftp line editing
only) and without zlib compression. GNU Wget is built with OpenSSL and zlib
but without PCRE2 regex filters and IDN/IRI support, to keep the static
binaries small; ordinary HTTP/HTTPS downloads are unaffected.

## Validation and removal

- Host: 11/11 package tests pass, including a fake-root install,
  idempotent re-run, unexpected-destination and dangling-symlink refusal,
  tamper refusal, uninstall, and the remount-log regression check. Protocol
  checks: sftp client ↔ packaged sftp-server over stdio; dropbear scp sink
  creates a file from a legacy `scp -t` stream; wget with the package wgetrc
  fetches HTTPS and rejects an expired certificate (rc=5).
- Car (2026-12-15, firmware 260128): install hash gate and five exposed
  commands verified; SMACK64 `_` on wrappers/binaries; SFTP batch put/get,
  modern SFTP-based scp and legacy `scp -O` round-trips all rc=0; wget HTTP
  and test-CA HTTPS 28-byte transfers rc=0; default-CA self-signed rejection
  rc=5; `wifi-daemon` active with CarPlay AP/SSH 2225 unchanged. The first
  install's ro-remount restore hit EBUSY because the mount command redirected
  output to the rootfs log (fixed above); `/` was restored manually. Uninstall
  was not run on the car.
- Removal deletes the wrappers and `/app` payload, leaves the wifi core
  untouched, and stops exposing the commands to new sessions.
