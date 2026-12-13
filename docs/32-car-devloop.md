# 32 — Car devloop: live UI screenshots

TARGET: Ioniq 5 Gen5W_L, firmware `NE_E.EUR.S5W_L.001.001.260128` (EU).

Status: **car-validated 2026-12-12 (v0.1.3)** for the `scourge-shot` package
install, on-car capture and desktop pull on the target car. The package-manager
apply/repair path is still WIP generally; this is one utility package's
evidence, recorded in `packages/scourge-shot/docs/STATUS.md`.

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

# Diagnostics: weston PID, runtime dir, socket, screenshooter.
"$SHOT" --check

# One PNG.
"$SHOT" --output /tmp/home.png

# A timed burst; frames are /tmp/transition-001.png ... transition-004.png.
"$SHOT" --shots 4 --interval 0.5 --output /tmp/transition.png
```

`--frames` streams framed PNGs to stdout for the desktop puller; `--stdout`
streams one raw PNG. The CLI auto-discovers the running weston's
`XDG_RUNTIME_DIR`, checks that `wayland-0` is a real socket, validates the PNG
header, refuses symlink destinations, and writes atomically through an
unpredictable temp file in the destination directory with mode `0600`. Its
`/tmp` scratch directory and any active screenshooter are cleaned up on exit or
signal.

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
- The CLI writes only a private `/tmp` scratch directory and the requested
  output. The desktop client writes only its local output path.
- Screenshots can contain the owner profile avatar, contact names, map
  locations, Bluetooth names and media metadata. Keep them under the
  gitignored `captures/` tree, never commit them, and review before sharing.
- The car steps need owner approval. The desktop client enforces
  `SCOURGE_CAR_CONFIRM=1`; the package does not bypass that.

## Troubleshooting

| Symptom | Check |
|---|---|
| `--check` reports `socket=missing` | `pgrep weston`; `/proc/<pid>/environ`; `/run/user/root/wayland-0`; the display may be asleep |
| PNG is valid but black | the display is off/asleep; capture still worked (0.1.3 saw a 5,794-byte 1920x720 black frame) |
| `screenshooter=missing` | `/usr/libexec/weston-screenshooter` exists on 260128; use `--screenshooter` for another rootfs |
| `not parked: vehicle state is stale` | issue #10 development override; see the Park-gate note above |
| `output exists` | rerun with `--force` after reviewing the existing file |
| `refusing to write ... repository` | write under `captures/` or use `--allow-tracked` deliberately |
| Host-key mismatch | stop; verify the pinned car/Pi fingerprint; never disable host-key checking |
| `SSH capture failed` | check the Pi USB link (`usb0`, UDC, ARP, port 2224) and the package's `--check` output |

## Evidence (2026-12-12)

- Firmware 260128; weston PID 1083; `/run/user/root/wayland-0`.
- Final 0.1.3 plan `plan-f791d32593630a7f`; apply transaction
  `scourge-shot-1797090041-12742-0`; one file replaced from the exact 0.1.2
  prior hash. The installed payload hash matches the source payload; the car
  used the upgrade-bundle manifest variant (exact prior), while the committed
  manifest is the fresh-install variant.
- Release trail: 0.1.0 initial install, 0.1.1 review-fix upgrade, 0.1.2
  BusyBox-safe interval fix, 0.1.3 second-review safety fixes. The 0.1.3
  apply also recorded the car's root-mode H1 (the owner's manager setting,
  unchanged by this package) next to the unsigned-bundle H1.
- `scourge-shot --check`: `status=ok`.
- 0.1.3 capture: 1920x720, 5,794 bytes, display off (black frame); the
  3-frame burst at 0.3 s matched. Earlier live-UI evidence from the same
  capture path: the 0.1.2 EV settings screen at 1920x720, 160,360 bytes.
- Desktop pull over the Pi jump host with strict host keys. Screenshots stayed
  local and gitignored; no OEM or personal image is committed.

## See also

- Package detail: [`packages/scourge-shot/README.md`](../packages/scourge-shot/README.md)
  and [`SPEC.md`](../packages/scourge-shot/SPEC.md).
- Validation record: [`docs/STATUS.md`](../packages/scourge-shot/docs/STATUS.md).
- Package platform: `docs/25-package-platform.md`; recovery:
  `docs/30-recovery-contract.md`.
- Car asset capture (broader read-only pulls): `docs/23-car-assets.md`.
