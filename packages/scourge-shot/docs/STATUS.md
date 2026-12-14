# scourge-shot validation status

TARGET: Ioniq 5 Gen5W_L, firmware `NE_E.EUR.S5W_L.001.001.260128` (EU).
Package version: **0.1.3** (final review-fix release).

| Gate | Evidence | Status |
|---|---|---|
| Manifest/hash/scope | `python3 scripts/verify_bundle.py` | host: PASS |
| On-car CLI | `bash tests/test_cli.sh` (fake weston/screenshooter, temp race, TERM-ignoring child, FIFO, newline) | host: PASS |
| Desktop client | `python3 tests/test_shot_put.py` (fake ssh, tracked/relative guards, SSH failure, missing ssh) | host: PASS |
| Manager plan | `scourge-pkg plan` on the car | car: PASS (2026-12-12) |
| Manager apply | `scourge-pkg apply` 0.1.0 → 0.1.1 → 0.1.2 → 0.1.3 | car: PASS (2026-12-12) |
| Live capture | `scourge-shot --check`, single + burst | car: PASS (2026-12-12) |
| Desktop pull | `scourge-shot-put` through the Pi/Car SSH path | car: PASS (2026-12-12) |

The manifest still declares `validation: offline-only` because it was built
before the final car run. The evidence below is the record for the next
manifest revision; one utility package does not validate the manager
apply/repair path generally.

## Car evidence (2026-12-12)

- Car: firmware `NE_E.EUR.S5W_L.001.001.260128`; `weston` PID 1082 on
  `/run/user/root/wayland-0`; manager in the owner's root-mode setting.
- Final 0.1.3 plan: `plan-f791d32593630a7f`, consent
  `ba97d3c0ab3a500580d60868c4c33f3fdac7a6db4e7d0938b9f077842c24372c`;
  one file replace (old sha256 `5e8d540c...` → new
  `c52041e4ffc10a2fed63ce08727d0ce74c500aa0a0d87ca184c5a1e31d2ecfe2`);
  unsigned H1 and the car's root-mode H1 accepted and recorded.
- Final 0.1.3 apply: transaction `scourge-shot-1797090041-12742-0`, status
  `ok`, audit `ok`, changed
  `/app/share/scourge/packages/scourge-shot/bin/scourge-shot`, trust
  `unsigned`. Installed upgrade-manifest sha256
  `8cac836c7fc2fc6d888132c09978d159b05530ec3ac34f2066549f136229fffc`;
  installed payload sha256 matches the bundle.
- `scourge-shot --check`: `status=ok`, weston 1082, runtime
  `/run/user/root`, socket present, stock screenshooter present.
- 0.1.3 capture: 1920x720, 5,794 bytes, display off (black frame); a 3-frame
  burst at 0.3 s matched. The display-off result is expected, not a capture
  failure.
- Earlier live-UI evidence (0.1.2, same capture path): EV settings screen,
  1920x720, 160,360 bytes, sha256
  `8452183007c432b0f6977d2dc6930a934d78b83ad376a6e350ef682dd6db83bb`.
- The desktop pull ran through the Pi jump host (`-J`) with strict host-key
  checking. Screenshots stayed under gitignored `captures/car-screenshots/`
  and were not committed.

### Release trail

- `0.1.0` initial install, transaction `scourge-shot-1797085570-4854-0`.
- `0.1.1` review-fix upgrade: predictable-temp symlink race, bounded
  TERM-ignoring screenshooter, tracked-output guard, JSON/SSH exit handling.
- `0.1.2` car fix: BusyBox 1.23 `awk` crashes on `awk -v`, so the interval
  validation aborted before capture; the fix feeds the value on stdin.
  Transaction `scourge-shot-1797088035-25684-0`.
- `0.1.3` second-review fixes: `--check --json` now carries
  `ssh_returncode` and sets `ok` false on SSH failure; `--force` refuses
  non-regular files; no-force publish uses an atomic hard link; newline
  output paths are rejected; missing `ssh` is a clean error; parse-error JSON
  includes the SSH code/stderr. Transaction `scourge-shot-1797090041-12742-0`.
- All upgrades used an exact `prior` sha256, so the manager planned a `write`
  with the expected old hash and changed only the package file.
- The committed manifest is the fresh-install variant (`prior: absent`).
  The car used the upgrade-bundle manifest (`--prior-sha256`), so its
  recorded manifest sha `8cac83…` is the upgrade variant; the payload sha
  `c52041…` is shared by both.

### Apply-gate note (temporary)

The car's `scourged.service.d/assume-parked.conf` sets
`SCOURGE_ASSUME_PARKED=1` for the daemon, but the CLI also performs the Park
check locally. With the car off, the `vehicle.json` mtime was stale, so the
CLI refused with `not parked: vehicle state is stale`. The applies used the
same documented development override in the CLI environment:

```sh
SCOURGE_ASSUME_PARKED=1 scourge-pkg apply ...
```

This is the issue-#10 development unblock, not a scourge-shot feature or a
safety control. Never use it while driving; remove it when the native gear/IGN
source replaces the placeholder.

### Root mode

The car's manager was in the owner's `root` package mode during the final
upgrades, so the plan raised the platform `root-mode` H1 alongside the
unsigned bundle. Both disclosures were accepted for each transaction and
recorded in `accepted_warning_ids`; scourge-shot does not change the package
mode.

## Screenshot privacy

The live UI can include the owner profile avatar, contact, map, media and
Bluetooth data. Keep captures under the gitignored `captures/` tree, never
commit them, and review before sharing.
