# scourge-shot package specification

Status: schema-2 package contract for `scourge-shot`. Host tests pass. The
2026-12-15 v0.2.1 upgrade/capture/pull/rotation manager plan/apply car
evidence applies only to the locally built 0.2.0→0.2.1 upgrade-bundle manifest
`381cc679e31d0f62e2d9a5d463ad81678f229246cec873436adb41f251f25d23` (exact
prior hash). The committed fresh-install manifest
`0b28af2860090a76e8cdc636d69ea33056cb9353fc1ececfe8c793e6ee7c39b9`
(`prior: absent`) declares `validation: offline-only` and is not
car-validated; plans from it must keep that disclosure. The recorded car run
discloses unsigned-H1 devloop consent, root-mode H1 and the CLI Park
override; it is single-package evidence only, not fresh-install,
signed-release or general manager validation. Evidence and the historical
apply-gate disclosure are in `docs/STATUS.md`; see
`docs/38-installation-and-migration.md` for the manager-first
installation/migration flow.

## Package identity

| Field | Value |
|---|---|
| id | `scourge-shot` |
| lineage | `scourge.shot` |
| version | `0.2.1` |
| class / scope | `task` / `package` |
| firmware | `NE_E.EUR.S5W_L.001.001.260128` |
| arch | `x86_64` |
| protected / removable | `false` / `true` |
| reboot | not required |
| UI / services / system changes | none |

The bundle is `manifest.json` + `payload/`. `scripts/verify_bundle.py` checks
the manifest hash/size gates, the package-owned destination, the payload
inventory and the `prior` shape offline. `scourge-pkg plan` remains the
authoritative gate.

Installed file:

```text
payload/bin/scourge-shot
  -> /app/share/scourge/packages/scourge-shot/bin/scourge-shot
     mode 0755, uid/gid 0, prior absent (fresh-install manifest)
```

No other file is installed. The committed manifest is the fresh-install
variant. `scripts/build_bundle.sh --prior-sha256 <installed-sha256>` rewrites
only the output bundle's file prior for an upgrade; the source manifest stays
fresh. `scripts/set_bundle_prior.py` deliberately supports one-file bundles
only. `host/`, `tests/`, `docs/` and `config/` are source
tree material and are not part of the manager bundle.

## On-car CLI

```text
scourge-shot [--check] [--output PATH] [--save-dir DIR] [--max-bytes N]
             [--no-save] [--stdout | --frames]
             [--shots N] [--interval SEC] [--timeout SEC]
             [--runtime-dir DIR] [--display NAME]
             [--screenshooter PATH] [--force] [--json]
             [--version] [--help]
```

Defaults:

- `--shots 1`, `--interval 0.5`, `--timeout 15`.
- `--display` defaults to `$WAYLAND_DISPLAY`, then `wayland-0`.
- Runtime discovery: `$XDG_RUNTIME_DIR` when the socket exists, then the
  running weston's `/proc/<pid>/environ`, then `/run/user/root` and
  `/var/run/user/root`.
- Screenshooter: `$SCOURGE_SCREENSHOOTER`, then
  `/usr/libexec/weston-screenshooter`, then `weston-screenshooter` on `PATH`.
- Save directory defaults to `/log_data/scourge/screenshots` (override with
  `--save-dir` or `$SCOURGE_SHOT_DIR`); `--max-bytes` defaults to 104857600
  (100 MiB; `0` disables pruning).
- Without `--output`, a file capture goes to
  `<save-dir>/scourge-shot-<UTC>-<pid>.png`; bursts append `-NNN.png`.
  `--frames`/`--stdout` also save each frame there unless `--no-save` is set.
- Runtime/socket discovery requires a real Unix socket (`test -S`), not just
  an existing path.

Validation and limits:

- `--shots` is 1–120; `--interval` is 0–60; `--timeout` is 1–60 seconds.
- `--save-dir` must be absolute and contain no whitespace;
  `--max-bytes` is a non-negative integer ≤ 1 GiB; `--no-save` is only valid
  with `--stdout`/`--frames`.
- `--stdout` requires one shot; `--frames` owns stdout and cannot use
  `--output`; `--json` is only for local output or `--check`.
- Rotation counts only `scourge-shot-*.png` in the save directory. After each
  save, oldest files are removed until the total is ≤ `--max-bytes`; the
  just-saved newest file is always kept, even if it alone exceeds the cap.
  Explicit `--output` outside the save directory is not rotated.
- PNG must be at least a 24-byte header with the PNG signature, an `IHDR`
  chunk and non-zero dimensions ≤ 32768.
- Local writes are atomic (`mktemp` in the destination directory, copy, then
  hard-link publish for no-force; `mv -f` with `--force`), mode `0600`;
  predictable temp names are never used. Existing regular files need
  `--force`; symlinks, directories and other non-regular files (FIFO, socket,
  device) are always refused. Output paths containing a newline or carriage
  return are rejected so `--json` stays valid.
- The screenshooter runs in a private `mktemp -d` directory under `/tmp` and
  the directory is removed by an `EXIT` trap. `INT`/`TERM`/`HUP` exit through
  the same cleanup.
- The per-frame watchdog reports the timeout, sends `TERM`, waits a bounded
  grace, then sends `KILL` and reaps. `INT`/`TERM`/`HUP` exit through the same
  cleanup, which kills the active screenshooter and removes the sibling temp.

Exit codes: `0` success, `2` usage, `3` capture/check/SSH-side failure, `4`
invalid PNG or refused output.

### Frame protocol (`--frames`)

One header line, then exactly `size` bytes:

```text
SCOURGE_SHOT <index> <size>\n
<PNG bytes>
```

A failed frame emits `SCOURGE_SHOT_FAIL <index> <exit-code>\n` and the CLI
continues to the next frame. The overall exit is non-zero when any frame
failed. The header index is 1-based. `--stdout` emits one raw PNG with no
header.

### Check JSON (`--check --json`)

```json
{
  "version": "0.2.1",
  "ok": true,
  "weston_pid": "1082",
  "runtime_dir": "/run/user/root",
  "display": "wayland-0",
  "socket": "present",
  "screenshooter": "/usr/libexec/weston-screenshooter",
  "save_enabled": true,
  "save_dir": "/log_data/scourge/screenshots",
  "save_dir_present": true,
  "save_bytes": 2823793,
  "max_bytes": 104857600
}
```

`ok` is true only when a weston PID, the socket and an executable screenshooter
are all present. The save fields report the save directory, whether it exists,
the bytes of `scourge-shot-*.png` in it, and the cap; the check does not create
the directory. The check is read-only. The desktop client always adds
`ssh_returncode`; it sets `ok` false when the SSH process exits non-zero,
even if the remote check JSON said true, and includes `remote_stderr` on
failure.

## Desktop client `scourge-shot-put`

Runs the installed CLI with `--frames` (or `--check --json`) over one SSH
connection. Requirements:

- `SCOURGE_CAR_CONFIRM=1` for every real connection; `--dry-run` is exempt.
- `StrictHostKeyChecking=yes`; host-key mismatch is a stop.
- Profile file `config/car_ssh.local` with `CAR_SSH_HOST`, `CAR_SSH_PORT`,
  `CAR_SSH_JUMP`, `CAR_SSH_IDENTITY`; CLI options override. The file is
  ignored by `*.local`.
- Default SSH target/bin: the installed
  `/app/share/scourge/packages/scourge-shot/bin/scourge-shot`; override with
  `--remote-bin` for a different install root.
- Default output: `captures/car-screenshots/car-<UTC>[-NNN].png` in this
  repository. Explicit outputs inside the repository are resolved to their real
  path and refused when git does not ignore them or does track them;
  `--allow-tracked` is the explicit override. Git errors fail closed.
- Car copies: pulls save to the car's save directory by default; pass
  `--no-save-car` for stream-only, or `--remote-save-dir` /
  `--remote-max-bytes` to override the car directory/cap.
- Output files are atomic `0600` (unpredictable `mkstemp` temp, fsync,
  hard-link no-clobber publish or `os.replace` with `--force`), existing
  regular files need `--force`, and symlinks or other non-regular files are
  never replaced. `--interval` is sent as a fixed decimal, never scientific
  notation. `--timeout` is the overall SSH timeout and must cover a burst.
- Remote stderr is kept for failures; the car's post-quantum warning lines are
  filtered from success output.

Tests: `tests/test_cli.sh` (on-car CLI with a fake weston/screenshooter),
`tests/test_manifest.py` (hash/scope gate), `tests/test_shot_put.py` (fake ssh
and screenshooter end to end). `tools/vm/tests/test_scourge_shot.py` wires the
three into the repository test gate.
