# Car-day evidence — V0.8/V0.9 package validation

Copy this file to a local, gitignored location for the run. Do not commit the
filled copy. Use absolute paths only in the local copy, never in git.

## Run identity

| Field | Value |
|---|---|
| Date/time (UTC) | `<YYYY-MM-DDThh:mm:ssZ>` |
| Operator | `<owner>` |
| Vehicle / VIN (local only) | `<vehicle>` |
| Repo commit | `<git rev-parse HEAD>` |
| Worktree dirty | `<clean | list changed files>` |
| Image version | `<V0.8 | V0.9 | other>` |
| Image sha256 | `<64 hex>` |
| Firmware (`/etc/version`) | `<string>` |
| Panel width | `<1920 | 1280>` |
| Boot ID before | `</proc/sys/kernel/random/boot_id>` |
| Boot ID after reboot | `<...>` |
| Manager version / state_revision | `<...>` |

## Preflight

| Run | Exit | FAIL count | WARN count | PENDING count | Output file |
|---|---:|---:|---:|---:|---|
| Before install | `<0/1>` | `<n>` | `<n>` | `<n>` | `<path>` |
| After reboot | `<0/1>` | `<n>` | `<n>` | `<n>` | `<path>` |

Accepted warnings (ID and reason):

- `<warning-id>` — `<reason>`

Unexpected warnings:

- `<none | ...>`

PENDING checks and how each was resolved (`PENDING` is not a pass):

- `<check>` — `<host-side validation / accepted, reason>`

## Bundles

**A plan trust result of `unsigned` is a STOP on a car.** Record it under Stop
conditions and do not apply. A car run needs `signed:<key-id>`; `--allow-unsigned`
is host/VM local testing only and is never a car-side substitute (docs/30 §1).

| Package | Bundle sha256 | Trust (`signed:<key-id>`; unsigned = STOP) | Plan ID | consent_fp | Receipt ID | Apply status |
|---|---|---|---|---|---|---|
| `tweaks-core` | `<sha>` | `<signed:...>` | `<plan-...>` | `<sha>` | `<...>` | `<ok/failed>` |
| `tweaks` | `<sha>` | `<...>` | `<...>` | `<...>` | `<...>` | `<...>` |
| `tweaks-night-mode` | `<sha>` | `<...>` | `<...>` | `<...>` | `<...>` | `<...>` |
| `tweaks-deep-red` | `<sha>` | `<...>` | `<...>` | `<...>` | `<...>` | `<...>` |
| `tweaks-disclaimer` | `<sha>` | `<...>` | `<...>` | `<...>` | `<...>` | `<...>` |
| `tweaks-auto-dst` | `<sha>` | `<...>` | `<...>` | `<...>` | `<...>` | `<...>` |
| `tweaks-ota-block` | `<sha>` | `<...>` | `<...>` | `<...>` | `<...>` | `<...>` |
| `reboot` | `<sha>` | `<...>` | `<...>` | `<...>` | `<...>` | `<...>` |

Accepted Hard warnings per package:

| Package | Accepted warning IDs | H1 confirmed |
|---|---|---|
| `tweaks-core` | `<none | ids>` | `<yes/no/n-a>` |
| `tweaks` | `<...>` | `<...>` |
| `tweaks-night-mode` | `<...>` | `<...>` |
| `tweaks-deep-red` | `<...>` | `<...>` |
| `tweaks-disclaimer` | `<...>` | `<...>` |
| `tweaks-auto-dst` | `<...>` | `<...>` |
| `tweaks-ota-block` | `<...>` | `<...>` |
| `reboot` | `<...>` | `<...>` |

Soft warnings and notes:

- `<package>` — `<warning text>`

## Verify

| Package | `status` result | `verify` result | Evidence file |
|---|---|---|---|
| `tweaks-core` | `<ok>` | `<ok>` | `<path>` |
| `tweaks` | `<...>` | `<...>` | `<...>` |
| `tweaks-night-mode` | `<...>` | `<...>` | `<...>` |
| `tweaks-deep-red` | `<...>` | `<...>` | `<...>` |
| `tweaks-disclaimer` | `<...>` | `<...>` | `<...>` |
| `tweaks-auto-dst` | `<...>` | `<...>` | `<...>` |
| `tweaks-ota-block` | `<...>` | `<...>` | `<...>` |
| `reboot` | `<...>` | `<...>` | `<...>` |

## Services and endpoints

| Check | Before reboot | After reboot |
|---|---|---|
| `tweaks-core.service` enabled/active | `<...>` | `<...>` |
| `reboot-daemon.service` enabled/active | `<...>` | `<...>` |
| `GET 127.0.0.1:8091/status` | `<ok>` | `<ok>` |
| `GET 127.0.0.1:8092/status` | `<ok>` | `<ok>` |
| `GET 127.0.0.1:8094/health` | `<ok>` | `<ok>` |
| `GET 127.0.0.1:8094/vehicle` (`parked:true`) | `<...>` | `<...>` |
| One Tweaks tile / one Reboot tile | `<yes/no>` | `<yes/no>` |
| Tile opens the correct page | `<yes/no>` | `<yes/no>` |

## Registry and layout

| Item | Before reboot | After reboot |
|---|---|---|
| `GET /layout/rev` | `<json>` | `<json>` |
| `sha256/layout.json` (`/rw_data/scourge/ui/layout.json`) | `<sha>` | `<sha>` |
| `sha256/registry.json` (`/rw_data/scourge/ui/registry.json`) | `<sha>` | `<sha>` |
| `tweaks.json` sha256 (`/rw_data/scourge/ui/registry/tweaks.json`) | `<sha>` | `<sha>` |
| `network.json` sha256 (if present) | `<sha>` | `<sha>` |
| `oem_layout.json` sha256 | `<sha>` | `<sha>` |
| bundle sha256 / `manifest.json` sha256 unchanged | `<yes/no>` | `<yes/no>` |

## Reboot and independence

| Case | Result | Evidence |
|---|---|---|
| Clean UI reboot, no pinhole | `<pass/fail>` | `<boot id, log>` |
| All eight packages persist after reboot | `<pass/fail>` | `<status JSON>` |
| Reboot page served by 8092 | `<pass/fail>` | `<screenshot, /status>` |
| Tweaks controls served by 8091 | `<pass/fail>` | `<screenshot, /status>` |
| Remove-Tweaks-keeps-Reboot proof | `<not run | pass/fail>` | `<separate approval ref>` |
| Remove-Reboot-keeps-Tweaks proof | `<not run | pass/fail>` | `<separate approval ref>` |

## Rollback

| Field | Value |
|---|---|
| Pre-declared rollback path | `<package removals | reflash + /rw_data restore>` |
| `/rw_data` backup location (local) | `<path>` |
| Backup sha256 / manifest | `<sha>` |
| Rollback exercised | `<no | yes>` |
| Rollback result | `<not run | complete | incomplete>` |

## Screenshots

| File | sha256 | Surface | Parked |
|---|---|---|---|
| `<file.png>` | `<sha>` | `<Home / Tweaks / Reboot / warning>` | `<yes>` |

## Stop conditions hit

Record every stop, even if recovered:

| Time | Condition | Action | Evidence |
|---|---|---|---|
| `<...>` | `<preflight FAIL / unsigned trust / missing signature / not parked / stale plan / ...>` | `<stopped / rolled back>` | `<path>` |

## Result

| Field | Value |
|---|---|
| Overall | `<BLOCKED | FAIL | INCOMPLETE | PASS-pending-review>` |
| Car-validated claim | `<none — this run still needs review>` |
| Reviewer | `<name/model>` |
| Follow-up issues | `<links/notes>` |
