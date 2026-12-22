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
upgrade install, on-car capture, log_data storage/rotation and desktop pull
**only for the locally built 0.2.0→0.2.1 upgrade-bundle manifest**
(`381cc679e31d0f62e2d9a5d463ad81678f229246cec873436adb41f251f25d23`);
see `docs/STATUS.md` for the receipts, upgrade trail, disclosure of the
unsigned-H1/root-mode/CLI Park-override devloop use and hashes. The committed
fresh-install manifest (`0b28af2860090a76e8cdc636d69ea33056cb9353fc1ececfe8c793e6ee7c39b9`,
`prior: absent`) remains `validation: offline-only` and is not car-validated;
plans from it must keep that disclosure. Host tests pass. This is one utility
package's evidence, not general validation of the manager apply/repair,
fresh-install or signed-release path.

## Install (schema-2 manager)

Follow `docs/38-installation-and-migration.md` §2.4/§5 for the manager-first
flow (the legacy routes are deprecated). The car must be parked/off-road and
already run the SCOURGE package manager. Build the clean bundle on the
desktop:

```sh
make -C packages/scourge-shot bundle
```

The committed manifest is the fresh-install variant (`prior: absent`, sha
`0b28af28…`). It still declares `validation: offline-only` and was not the
car-tested artifact; its plans must retain the `validation-not-car` /
`missing-car-evidence` Soft disclosures. Do not describe this fresh manifest
as car-validated.

For an upgrade bundle with an exact installed prior hash:

```sh
make -C packages/scourge-shot bundle-upgrade PRIOR=<installed-sha256>
```

The recorded 2026-12-15 car evidence applies only to the locally built
0.2.0→0.2.1 upgrade-bundle manifest (`381cc679…`). That record discloses the
owner's unsigned-H1 devloop consent, the platform root-mode H1 and the
issue-#10 CLI Park override while parked/off-road; it is historical
single-package evidence, not a repeatable instruction, not fresh-install or
signed-release validation, and not general manager validation. Do not copy
its `--allow-unsigned` or Park-override devloop steps onto a car; those are
host/VM devloop disclosures. Normal car installation requires signed release
bundles and provisioned trust (`docs/33`, `docs/38` §2.4).

Installed path:

```text
/app/share/scourge/packages/scourge-shot/bin/scourge-shot
```

The package installs no tile, service, systemd unit, `/etc` file or `/rw_data`
file. Remove it through the manager's normal approval flow in `docs/38`
§2.6; `scourge-shot` is a plain, non-migrated package.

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

Historical evidence: `docs/STATUS.md`. Manager-first runbook:
`docs/38-installation-and-migration.md`.
