# scourge-shot validation status

TARGET: Ioniq 5 Gen5W_L, firmware `NE_E.EUR.S5W_L.001.001.260128` (EU).
Package version: **0.2.1** (log_data storage + 100 MiB rotation).

| Gate | Evidence | Status |
|---|---|---|
| Manifest/hash/scope | `python3 scripts/verify_bundle.py` | host: PASS |
| On-car CLI | `bash tests/test_cli.sh` (stream save, rotation, keep-newest, FIFO, newline, timeout) | host: PASS |
| Desktop client | `python3 tests/test_shot_put.py` (fake ssh, car-save/rotation, tracked/relative guards, SSH failure) | host: PASS |
| Manager plan | `scourge-pkg plan` on the car (upgrade bundle only) | car: PASS (2026-12-15; manifest `381cc679…`) |
| Manager apply | `scourge-pkg apply` 0.2.0 → 0.2.1 (upgrade bundle only) | car: PASS (2026-12-15; manifest `381cc679…`) |
| Live capture / storage | default `/log_data/scourge/screenshots`, `--check` | car: PASS (2026-12-15) |
| Rotation | shell-only cap test in `/log_data/scourge/screenshots-test` | car: PASS (2026-12-15) |
| Desktop pull | `scourge-shot-put` over SSH port 2225 | car: PASS (2026-12-15) |

The committed manifest is the fresh-install variant (`prior: absent`, sha256
`0b28af2860090a76e8cdc636d69ea33056cb9353fc1ececfe8c793e6ee7c39b9`) and still
declares `validation: offline-only`. It was **not** the car-tested artifact:
plans from it must keep the `validation-not-car` / `missing-car-evidence` Soft
disclosures, and it must not be called car-validated. The 2026-12-15 car
evidence below applies only to the locally built 0.2.0→0.2.1 **upgrade-bundle**
manifest sha256
`381cc679e31d0f62e2d9a5d463ad81678f229246cec873436adb41f251f25d23` (exact
prior hash), not to the committed fresh manifest, not to fresh installs, and
not to signed release policy or the manager apply/repair path generally. No
new manifest revision is claimed here.

## Car evidence (2026-12-15)

- Car: firmware `NE_E.EUR.S5W_L.001.001.260128`; `weston` PID 1084 on
  `/run/user/root/wayland-0`; manager in the owner's root-mode setting;
  SSH on port **2225** through the Pi jump host.
- Final 0.2.1 plan `plan-938362c9e4e9cb97`; apply transaction
  `scourge-shot-1797324626-9806-0`; status/audit `ok`; one file replaced from
  the exact 0.2.0 prior hash. Installed upgrade-manifest sha256
  `381cc679e31d0f62e2d9a5d463ad81678f229246cec873436adb41f251f25d23`;
  installed payload sha256
  `da7ba9c239d7b83062ddf31c3c650fb6b6f8bfc1bd112df94e58dfc18b0cba1f`.
- Default save directory: `/log_data/scourge/screenshots` (mode 0700).
  `/log_data` is the 2.0 GiB ext4 rw log partition (1.7 GiB free at recon).
- `scourge-shot --check`: `status=ok`, `save_dir=/log_data/scourge/screenshots`,
  `save_dir_present=yes`, `max_bytes=104857600`.
- Direct 0.2.0 capture: 1920x720, 879,897 bytes; the host pull captured a
  further 880,699-byte frame. The 0.2.1 host pull captured the SCOURGE
  Diagnostics screen at 1920x720, 182,139 bytes, sha256
  `2746e64162120cfcff5046d872fbf85c77d4734a2d1726d3e7c2e4b289845e5a`.
- After the pulls: 4 files / 2,823,793 bytes in the default directory, under
  the 104,857,600-byte cap.
- Rotation test on the car (shell-only fixture in
  `/log_data/scourge/screenshots-test`, removed afterwards): three 400,000-byte
  `scourge-shot-old-*.png` files plus a new capture with
  `--max-bytes 1500000`; the two oldest were pruned and the newest remained.
  A second test with `--max-bytes 1` kept the just-saved newest file, proving
  the cap never deletes the current capture.
- Default 100 MiB cap test on the car: three 40,000,000-byte
  `scourge-shot-old-*.png` files plus a new capture with the default
  `--max-bytes`; the oldest was pruned and the remaining three files totalled
  80,188,866 bytes, under 104,857,600. The test directory was removed.
- The desktop pull ran over SSH port 2225 through the Pi jump host with strict
  host-key checking. Screenshots stayed under gitignored
  `captures/car-screenshots/` locally; the car copies are the rotated log_data
  files.

### Release trail

- `0.1.0` initial install; `0.1.1` review fixes; `0.1.2` BusyBox-safe
  interval; `0.1.3` second-review safety fixes.
- `0.2.0` log_data storage/rotation feature: default save directory
  `/log_data/scourge/screenshots`, 100 MiB cap pruning oldest
  `scourge-shot-*.png`, `--save-dir`/`--max-bytes`/`--no-save`, streams save
  to the directory by default, host client passes the save options.
- `0.2.1` keeps the newest file even if it alone exceeds `--max-bytes`; the
  0.2.0 car rotation test with a cap smaller than the new frame deleted that
  frame. Transaction `scourge-shot-1797324626-9806-0`.
- Upgrades used an exact `prior` sha256. The committed manifest is the
  fresh-install variant (`prior: absent`, sha256
  `0b28af2860090a76e8cdc636d69ea33056cb9353fc1ececfe8c793e6ee7c39b9`,
  `validation: offline-only` and not car-validated); the car used the locally
  built upgrade-bundle manifest (`--prior-sha256`, sha256
  `381cc679e31d0f62e2d9a5d463ad81678f229246cec873436adb41f251f25d23`). The
  payload `da7ba9c2…` is shared by both, but only the recorded upgrade-bundle
  manifest carries the car evidence.

### Apply-gate disclosure (historical; not an instruction)

The car's `scourged.service.d/assume-parked.conf` sets a development
assume-parked setting for the daemon, but the CLI also performs the Park check
locally. With the car off, `vehicle.json` was stale, so the CLI refused with
`not parked: vehicle state is stale`. The recorded 2026-12-15 applies used the
same documented issue-#10 development override in the CLI environment while
the car was parked and off-road.

That is a historical disclosure, not a repeatable instruction: it is not a
scourge-shot feature or a safety control, never a bypass to copy while driving
or as a general car procedure, and is to be removed when the native gear/IGN
source replaces the placeholder. Normal car releases require signed bundles
and provisioned trust (`docs/38` §2.4/§5, `docs/33`).

### Root mode

The car's manager was in the owner's `root` package mode during the upgrades,
so the plan raised the platform `root-mode` H1 alongside the unsigned bundle.
Both disclosures were accepted for each transaction and recorded in
`accepted_warning_ids`; scourge-shot does not change the package mode.

## Screenshot privacy

The live UI can include the owner profile avatar, contact, map, media and
Bluetooth data. Car copies live in root-only `/log_data/scourge/screenshots`
(0700/0600) and rotate at 100 MiB; local pulls stay under the gitignored
`captures/` tree. Never commit captures, and review before sharing.
