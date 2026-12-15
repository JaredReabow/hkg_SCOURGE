# 32 — Car devloop: live UI screenshots

TARGET: Ioniq 5 Gen5W_L, firmware `NE_E.EUR.S5W_L.001.001.260128` (EU).

Status: **car-validated 2026-12-15 (v0.2.1)** for the `scourge-shot` package
install, on-car capture, log_data storage/rotation and desktop pull on the
target car. The package-manager apply/repair path is still WIP generally; this
is one utility package's evidence, recorded in
`packages/scourge-shot/docs/STATUS.md`.

## Why

UI work previously needed a USB package round-trip or a QML restart just to
see whether a page looked right. `scourge-shot` turns a running Weston
session into a PNG on the desktop in about a second, so the loop becomes:

1. change/deploy the page (or invoke a stock screen),
2. capture it,
3. look at the image and iterate.

It is also useful for debugging: a screenshot shows which app is foreground,
whether an overlay is clipped, what the status bar reports, and what the car
did after a service restart.

## What is installed

The schema-2 manager package [`packages/scourge-shot/`](../packages/scourge-shot/)
installs one file:

```text
/app/share/scourge/packages/scourge-shot/bin/scourge-shot
```

It is a small POSIX-sh CLI that runs the stock
`/usr/libexec/weston-screenshooter` against the live socket. It installs no
tile, no service, no unit and no `/rw_data` file. The desktop half,
`packages/scourge-shot/host/scourge-shot-put`, is a repository tool; it is not
installed on the car.

Screenshots are saved on the log-data partition under
`/log_data/scourge/screenshots` (mode 0700, files 0600). The directory keeps at
most 100 MiB of `scourge-shot-*.png`: after each save, the oldest files are
deleted until the total is at or below the cap. The just-saved newest file is
always kept, even if it alone exceeds the cap. Use `--save-dir` for another
directory and `--max-bytes` for a different cap (`0` disables pruning);
`--output` outside the save directory is user-managed and not part of the
rotation.

The package is removable through the manager's normal approval flow:

```sh
scourge-pkg remove scourge-shot --approve
```

A migrated receipt's inverse may ask for its own unsigned-removal consent flags;
`scourge-shot` is a plain, non-migrated package.

## Install

Build the clean bundle on the desktop:

```sh
make -C packages/scourge-shot bundle
```

The committed manifest is the fresh-install variant (`prior: absent`). For an
existing 0.1.x install, build the upgrade variant with its exact installed
payload hash:

```sh
make -C packages/scourge-shot bundle-upgrade PRIOR=<installed-sha256>
```

Copy `packages/scourge-shot/out/bundle/scourge-shot` to the car (for example
`/tmp/scourge-shot-bundle`), then plan and apply on the car:

```sh
scourge-pkg plan /tmp/scourge-shot-bundle --allow-unsigned --json
scourge-pkg apply /tmp/scourge-shot-bundle --approve --allow-unsigned \
  --accept-warning bundle.unsigned --confirm-h1 --consent-fp <plan-consent-fp>
```

The unsigned H1 warning is expected: package signing is deferred and this
bundle is trusted through the owner's repo and the recorded hashes. There is
no signing key or trust store step. This is the owner's devloop lane;
supported releases use the signed set (docs/33).

If the manager is in `root` package mode, the plan also raises the platform
root-mode H1. Accept it separately by the warning ID printed in that plan (the
2026-12-12 install used `--accept-warning warn-0b48bf00483ab568`); `--confirm-h1`
alone does not accept a warning. The package does not change the mode.

**Park-gate note (temporary, issue #10).** The car has no native gear/IGN
writer for `/rw_data/scourge/vehicle.json` yet, so the state file's mtime goes
stale while the car is off. `scourged.service.d/assume-parked.conf` sets the
documented `SCOURGE_ASSUME_PARKED=1` development override for the daemon, but
the **CLI** also performs the Park check locally. If `apply` refuses with
`not parked: vehicle state is stale`, run the CLI with the same override:

```sh
SCOURGE_ASSUME_PARKED=1 scourge-pkg apply ...
```

That is the issue-#10 development unblock, never a safety control. Do not use
it while driving; remove it when the native gear source lands. The 2026-12-12
install used it for the CLI only, with the car parked and off-road.

## Use on the car

```sh
SHOT=/app/share/scourge/packages/scourge-shot/bin/scourge-shot

# Diagnostics: weston/socket/screenshooter plus the save directory and bytes.
"$SHOT" --check

# One PNG in /log_data/scourge/screenshots (the 100 MiB-capped directory).
"$SHOT"

# A timed burst; frames are scourge-shot-<utc>-<pid>-001.png ... -004.png.
"$SHOT" --shots 4 --interval 0.5

# An explicit path outside the save directory is not auto-pruned.
"$SHOT" --output /tmp/home.png

# Override the directory/cap, or stream without saving.
"$SHOT" --save-dir /log_data/scourge/screenshots --max-bytes 104857600
"$SHOT" --no-save --frames --shots 4 --interval 0.5
```

`--frames` streams framed PNGs to stdout for the desktop puller; `--stdout`
streams one raw PNG. Both still save each frame to the save directory unless
`--no-save` is given. The CLI auto-discovers the running weston's
`XDG_RUNTIME_DIR`, checks that `wayland-0` is a real socket, validates the PNG
header, refuses symlink destinations, and writes atomically through an
unpredictable temp file in the destination directory with mode `0600`. Its
private `/tmp` scratch directory and any active screenshooter are cleaned up on
exit or signal.

## Use from the desktop

Create the ignored connection profile once:

```sh
cp packages/scourge-shot/config/car_ssh.local.example \
   packages/scourge-shot/config/car_ssh.local
$EDITOR packages/scourge-shot/config/car_ssh.local
```

Then:

```sh
export SCOURGE_CAR_CONFIRM=1        # only after the owner approves the car step
mkdir -p captures/car-screenshots

python3 packages/scourge-shot/host/scourge-shot-put --check
python3 packages/scourge-shot/host/scourge-shot-put
python3 packages/scourge-shot/host/scourge-shot-put \
  --shots 4 --interval 0.5 \
  --output captures/car-screenshots/transition.png
```

Defaults:

- Output lands under `captures/car-screenshots/` (gitignored), named
  `car-<UTC>.png`, with `-NNN` suffixes for bursts.
- The car also keeps each pulled frame in `/log_data/scourge/screenshots`
  (rotated at 100 MiB) unless `--no-save-car` is passed. Use
  `--remote-save-dir` / `--remote-max-bytes` to override the car directory or
  cap; `--check` reports the car `save_dir`/`save_bytes`/`max_bytes`.
- The client uses strict host-key checking, `BatchMode`, and the profile's
  host/port/jump; CLI options override the profile.
- `--dry-run` prints the exact SSH command without connecting; `--check` is a
  read-only car-side status report.
- `--json` returns paths, sizes, SHA-256 and dimensions for agents.

The client refuses to overwrite a regular file without `--force`, never
follows symlinks, and refuses an explicit output inside this repository unless
git both ignores it and does not track it. `--allow-tracked` is the deliberate
override; git errors fail closed. `--timeout` is the overall SSH timeout, so
raise it for long bursts.

### Typical devloop

```sh
# Before a UI change: capture the page you are about to touch.
python3 packages/scourge-shot/host/scourge-shot-put \
  --output captures/car-screenshots/before.png

# Deploy/restart the app through the normal package or QML path, then:
python3 packages/scourge-shot/host/scourge-shot-put \
  --output captures/car-screenshots/after.png

# For a transition, capture a short burst:
python3 packages/scourge-shot/host/scourge-shot-put \
  --shots 6 --interval 0.25 \
  --output captures/car-screenshots/transition.png
```

Use it with the UI guidance in `docs/ui/styleguide.md`,
`docs/ui/deployment-modes.md` and `docs/ui/ux-patterns.md`. A screenshot is
evidence of what the car rendered; it is not a substitute for checking the
vendor QML parser, the logs or the install receipt.

## Safety and privacy

- Capture is a normal Wayland client. It never restarts, kills or reconfigures
  weston. A client failure cannot take down the compositor; a weston crash
  still triggers the MICOM watchdog (see `docs/ui/deployment-modes.md`), so do
  not fuzz the compositor.
- The CLI writes a private `/tmp` scratch directory, a transient sibling temp,
  the requested output and the save directory (`/log_data/scourge/screenshots`
  by default). The desktop client writes only its local output path.
- Screenshots can contain the owner profile avatar, contact names, map
  locations, Bluetooth names and media metadata. Keep them under the
  gitignored `captures/` tree, never commit them, and review before sharing.
- The car steps need owner approval. The desktop client enforces
  `SCOURGE_CAR_CONFIRM=1`; the package does not bypass that.

## Troubleshooting

| Symptom | Check |
|---|---|
| `--check` reports `socket=missing` | `pgrep weston`; `/proc/<pid>/environ`; `/run/user/root/wayland-0`; the display may be asleep |
| PNG is valid but black | the display is off/asleep; capture still worked |
| `screenshooter=missing` | `/usr/libexec/weston-screenshooter` exists on 260128; use `--screenshooter` for another rootfs |
| `save_dir_present=no` or cannot create save dir | `/log_data` mount/permissions/df; use `--save-dir` for another directory |
| Save directory over 100 MiB | only `scourge-shot-*.png` in `--save-dir` count; the newest is always kept, and `--max-bytes` can be lowered/raised |
| `not parked: vehicle state is stale` | issue #10 development override; see the Park-gate note above |
| `output exists` | rerun with `--force` after reviewing the existing file |
| `refusing to write ... repository` | write under `captures/` or use `--allow-tracked` deliberately |
| Host-key mismatch | stop; verify the pinned car/Pi fingerprint; never disable host-key checking |
| `SSH capture failed` | check the Pi USB link (`usb0`, UDC, ARP, configured port) and the package's `--check` output |

## Evidence (2026-12-15)

- Firmware 260128; weston PID 1084; `/run/user/root/wayland-0`; SSH port 2225
  through the Pi jump host.
- Final 0.2.1 plan `plan-938362c9e4e9cb97`; apply transaction
  `scourge-shot-1797324626-9806-0`; one file replaced from the exact 0.2.0
  prior hash. The installed payload hash matches the source payload; the car
  used the upgrade-bundle manifest variant (exact prior), while the committed
  manifest is the fresh-install variant. The apply recorded the car's
  root-mode H1 (the owner's manager setting, unchanged by this package) next
  to the unsigned-bundle H1.
- Default save directory `/log_data/scourge/screenshots` (0700): after the
  pulls it held 4 files / 2,823,793 bytes, under the 104,857,600-byte cap.
- `scourge-shot --check`: `status=ok`, save directory present, max_bytes
  104857600.
- Live capture: the 0.2.1 host pull is the SCOURGE Diagnostics screen at
  1920x720, 182,139 bytes; earlier 0.2.0 frames were 879,897 / 880,699 bytes.
- Rotation test on the car: three 400,000-byte `scourge-shot-old-*.png` files
  plus a new capture with `--max-bytes 1500000` pruned the two oldest and kept
  the newest; a `--max-bytes 1` test kept the just-saved file. The default
  100 MiB cap was exercised with three 40,000,000-byte files plus a new
  capture: the oldest was pruned and the remaining total was 80,188,866 bytes,
  under 104,857,600.
- Release trail: 0.1.0 initial; 0.1.1 review fixes; 0.1.2 BusyBox-safe
  interval; 0.1.3 second-review safety fixes; 0.2.0 log_data storage/rotation;
  0.2.1 keep-newest fix.
- Desktop pulls stayed under gitignored `captures/car-screenshots/`; car
  copies live in the root-only log_data directory. No OEM or personal image is
  committed.

## See also

- Package detail: [`packages/scourge-shot/README.md`](../packages/scourge-shot/README.md)
  and [`SPEC.md`](../packages/scourge-shot/SPEC.md).
- Validation record: [`docs/STATUS.md`](../packages/scourge-shot/docs/STATUS.md).
- Package platform: `docs/25-package-platform.md`; recovery:
  `docs/30-recovery-contract.md`.
- Car asset capture (broader read-only pulls): `docs/23-car-assets.md`.
