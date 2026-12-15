# scourge-shot — car UI screenshots for the devloop

`scourge-shot` captures the live Weston UI on the head unit to PNG without a
USB cycle, a reboot or a QML rebuild. It is the screenshot half of the car UI
devloop: change a page, capture it, look at it.

Two pieces:

- **`scourge-shot`** — a schema-2 SCOURGE package installed on the car. A
  small POSIX-sh CLI that finds the running weston socket and runs the stock
  `weston-screenshooter`.
- **`scourge-shot-put`** — a desktop Python client that runs the installed CLI
  over SSH, validates the framed PNGs and writes them to a gitignored local
  directory.

Status: **car-validated 2026-12-15 (v0.2.1)** on firmware 260128 for the
install, on-car capture, log_data storage/rotation and desktop pull; see
`docs/STATUS.md` for the receipts, hashes, upgrade trail and the temporary
apply-gate note. Host tests pass. This is one utility package's evidence, not
a general validation of the manager apply path.

## Install (schema-2 manager)

The car must be parked/off-road and already run the SCOURGE package manager.
Build the clean bundle on the desktop:

```sh
make -C packages/scourge-shot bundle
```

The committed manifest is the fresh-install variant (`prior: absent`). To
upgrade an existing install, build the upgrade variant with its exact current
payload hash:

```sh
make -C packages/scourge-shot bundle-upgrade PRIOR=<installed-sha256>
```

Copy `packages/scourge-shot/out/bundle/scourge-shot` to the car (for example
under `/tmp/scourge-shot-bundle`) and run:

```sh
scourge-pkg plan /tmp/scourge-shot-bundle --allow-unsigned --json
scourge-pkg apply /tmp/scourge-shot-bundle --approve --allow-unsigned \
  --accept-warning bundle.unsigned --confirm-h1 --consent-fp <plan-consent-fp>
```

The bundle is unsigned, so the manager raises the H1 `bundle.unsigned`
warning. Accepting it is the owner's explicit repo-trust decision; there is no
signing key or trust store involved. The plan also discloses that the package
is not yet car-validated.

If the manager is in `root` package mode, the plan also raises the platform
root-mode H1. Accept it separately by the warning ID printed in that plan (the
2026-12-12 install used `--accept-warning warn-0b48bf00483ab568`); `--confirm-h1`
alone does not accept a warning. scourge-shot does not change the mode.

If the car's `vehicle.json` is stale (no native gear/IGN writer yet, issue
#10), the CLI's local Park check refuses the apply even when the daemon's
`assume-parked.conf` is set. The documented development unblock must prefix
the **CLI** command as well:

```sh
SCOURGE_ASSUME_PARKED=1 scourge-pkg apply ...
```

Never use that override while driving; it is not a safety control. Remove it
when the native gear source lands.

Installed path:

```text
/app/share/scourge/packages/scourge-shot/bin/scourge-shot
```

The package installs no tile, service, systemd unit, `/etc` file or `/rw_data`
file. Remove it through the manager's normal approval flow:

```sh
scourge-pkg remove scourge-shot --approve
```

A migrated receipt's inverse may ask for its own unsigned-removal consent flags;
`scourge-shot` is a plain, non-migrated package.

## Use on the car

```sh
# Diagnostics: compositor plus save-dir state.
/app/share/scourge/packages/scourge-shot/bin/scourge-shot --check

# One PNG in /log_data/scourge/screenshots.
/app/share/scourge/packages/scourge-shot/bin/scourge-shot

# A timed burst; frames are scourge-shot-<utc>-<pid>-001.png ... -004.png.
/app/share/scourge/packages/scourge-shot/bin/scourge-shot \
  --shots 4 --interval 0.5

# Explicit path outside the save directory (not auto-pruned).
/app/share/scourge/packages/scourge-shot/bin/scourge-shot --output /tmp/home.png

# Override directory/cap, or stream without saving.
/app/share/scourge/packages/scourge-shot/bin/scourge-shot \
  --save-dir /log_data/scourge/screenshots --max-bytes 104857600
/app/share/scourge/packages/scourge-shot/bin/scourge-shot \
  --no-save --frames --shots 4 --interval 0.5
```

The default directory is `/log_data/scourge/screenshots` (0700, files 0600).
After each save, the oldest `scourge-shot-*.png` files are deleted until the
total is at or below 100 MiB (`--max-bytes`, default 104857600; `0` disables
pruning). The newest file is always kept, even if it alone exceeds the cap.
`--output` outside the save directory is user-managed and not rotated.

`--frames` streams framed PNGs to stdout for the desktop client; `--stdout`
streams one raw PNG. Both save each frame to the save directory unless
`--no-save` is given. The CLI auto-discovers the running weston's
`XDG_RUNTIME_DIR`, verifies that the Wayland path is a real socket, validates
the PNG header, refuses symlink destinations, and writes atomically through an
unpredictable temp file with mode `0600`. A hung screenshooter is bounded by
`--timeout` (TERM, grace, KILL, reap); signal cleanup removes the scratch
directory and kills the active child.

## Use from the desktop

```sh
cp packages/scourge-shot/config/car_ssh.local.example \
   packages/scourge-shot/config/car_ssh.local   # gitignored
$EDITOR packages/scourge-shot/config/car_ssh.local

mkdir -p captures/car-screenshots
SCOURGE_CAR_CONFIRM=1 python3 packages/scourge-shot/host/scourge-shot-put
SCOURGE_CAR_CONFIRM=1 python3 packages/scourge-shot/host/scourge-shot-put \
  --shots 4 --interval 0.5 --output captures/car-screenshots/transition.png
```

The default desktop output directory is `captures/car-screenshots/` (ignored).
The car also keeps every pulled frame in `/log_data/scourge/screenshots`
(rotated at 100 MiB); pass `--no-save-car` to stream only, or
`--remote-save-dir` / `--remote-max-bytes` to override. `--check` reports the
car `save_dir`/`save_bytes`/`max_bytes`. The client refuses unignored or
tracked outputs unless `--allow-tracked`, never follows symlinks, fails closed
if git cannot answer, and requires `SCOURGE_CAR_CONFIRM=1` for every real SSH
connection. `--timeout` is the overall SSH timeout, so raise it for long
bursts.
`--check` reports the car-side state without capturing; `--dry-run` prints the
exact SSH command.

## Safety and privacy

- Capture is a normal Wayland client. It never restarts, kills or reconfigures
  weston; a client failure does not take down the compositor.
- The CLI writes only a temporary directory under `/tmp`, a transient sibling
  temp next to the requested output for the atomic publish, and the output
  itself. The scratch and sibling temps are removed on exit or signal.
- Screenshots can contain the owner profile avatar, contact names, map
  locations, Bluetooth names and media metadata. Car copies live in root-only
  `/log_data/scourge/screenshots` (0700/0600) and rotate at 100 MiB; local
  pulls stay under `captures/` (ignored). Never commit them, and review before
  sharing.
- The desktop client keeps host-key checking on; a host-key mismatch is a
  stop, not a prompt to disable verification.

## Develop and verify

```sh
make -C packages/scourge-shot test      # CLI, manifest and host-client tests
make -C packages/scourge-shot verify    # manifest/hash/scope gate
make -C packages/scourge-shot bundle    # out/bundle/scourge-shot
make -C packages/scourge-shot manifest  # refresh hashes after a payload edit
```

`tools/vm/tests/test_scourge_shot.py` runs the same package tests from the
repository pre-push gate.

## Files

```text
manifest.json                 schema-2 package contract
payload/bin/scourge-shot      installed on-car CLI
host/scourge-shot-put         desktop client
config/car_ssh.local.example  connection-profile template
scripts/build_bundle.sh       clean manager bundle
scripts/set_bundle_prior.py   exact prior for an upgrade bundle
scripts/verify_bundle.py      offline hash/scope gate
tests/                        host tests
docs/STATUS.md                validation evidence
```

Full narrative and devloop workflow: `docs/32-car-devloop.md`.
