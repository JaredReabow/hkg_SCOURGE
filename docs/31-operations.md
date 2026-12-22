# 31 — Operations: audit, support bundles, logs and the recovery runbook

TARGET: Ioniq 5 Gen5W_L (Linux x86-64), firmware `NE_E.EUR.S5W_L.001.001.260128` (EU).

**Status: implemented and host/VM-tested, not car-validated.** The audit trail,
the support bundle, the health document and the log sink are covered by Rust
unit/integration tests and shell tests that run against a real `scourge-pkg`
binary. None of it has been exercised on the car. Retention below is
implemented where stated; the gaps in §6 are target work, not behavior.

Paths are relative to `packages/manager/crates/` unless stated otherwise. The
state root defaults to `/rw_data/scourge` (`scourge-core/src/state.rs:24`).

## 1. The audit trail

`scourge-pkg audit [--json] [--limit N]` reads `state/audit/events.jsonl` and
never writes it — a read creates no file, a rotation happens only on append
(`scourged/src/lib.rs:729`, `scourge-core/src/audit.rs:163`).

**Append semantics.** One JSON object per line, mode `0640`. Each append opens
in append mode, writes, `sync_data()`s, then fsyncs the parent directory, so a
new dirent that is not fsynced cannot vanish in a power cut and silently lose
the intent (`audit.rs:163`). The trail is bounded at 4 MiB with exactly one
rotation: past the cap the file is renamed to `events.jsonl.1` and the previous
`.1` is deleted (`audit.rs:40`, `audit.rs:170`). It is append-only in effect,
not tamper-evident — there is no hash chain or signature, by design
(`audit.rs:17`).

**Record shape.** `{schema, time, actor, operation, package, result, phase,
transaction, detail}` (`audit.rs:73`). The five required fields are `time,
actor, operation, package, result`; a line missing one is counted and skipped,
never interpreted (`audit.rs:66`). `actor` is the constant `scourge-pkg`
(`audit.rs:47`).

**Intents are written only where a plan is committed.** An `intent` (result
`pending`) is written before the first effect and is **blocking**: the mutation
must not happen if it cannot be recorded (`audit.rs:195`). Today that is exactly
`apply` and `remove` (`transaction.rs:3168`) and `transfer`
(`transaction.rs:4498`). Config, job, layout and adoption mutations take the
mutation guard but write no audit intent. Source mutations are outside the guard
altogether: `source add` saves the index with no lock, and
`source switch`/`reset` serialise on their own `state/sources.lock.flock`
(`scourge-core/src/source.rs:971`), never on `state/install.lock`. None of them
writes an intent or an outcome, so an empty or clean trail is not evidence that
they did not run. For the two that do record one, an `outcome` is
written after the commit record and is best-effort (`audit.rs:218`). Results are
`applied`, `removed`, `rolled-back`, `failed` (`audit.rs:56`). An intent with no
outcome reads as `interrupted` (`audit.rs:64`) — that is the signal of a crash,
not of a corrupt line.

**`audit-degraded`.** A failed *outcome* append never undoes a commit. Instead
`state/audit.status` is written as `{status: "degraded", transaction, reason,
at}` (`audit.rs:249`) and the receipt carries `audit: degraded`. The condition
is cleared only by a later successful outcome append (`audit.rs:234`); there is
no command that clears it by hand (`clear_status` has exactly one caller,
`audit.rs:263`). An unreadable status file reads as degraded, not healthy
(`audit.rs:275`). It is visible in three places: `self status` prints
`audit=degraded audit_transaction=… audit_reason=…` (`scourged/src/lib.rs:987`),
`/health` reports `"audit": "degraded"` (`scourge-core/src/support.rs:348`), and
the support bundle's `audit.json` carries the same document.

Reading is tolerant: a missing file is an empty trail, malformed lines are
counted as `skipped` with a warning on stderr, and `--limit` keeps the newest
tail clamped to 5000 (`audit.rs:42`, `audit.rs:357`).

Tests: `audit.rs:432`, `scourge-core/tests/ops.rs:154` (intent → effect →
outcome), `ops.rs:174` (malformed counted, status stays ok),
`packages/manager/tests/test_ops.sh:54` (read-only, counts, limit,
interrupted). The two degraded cases in `ops.rs:289` are gated behind
`feature="test-hooks"` and no script passes it, so the degraded path is covered
by the shell test rather than by default `cargo test`.

## 2. Support bundle

`scourge-pkg support bundle [--out FILE]` writes one tar.gz assembled from
producers, never by walking a directory (`scourge-core/src/support.rs:3`).
Default name is `scourge-support-<epoch>.tar.gz` in the current directory
(`scourged/src/lib.rs:877`).

**The allowlist is the whole surface** (`support.rs:36`):

```
audit.json  bundle.json  health.json  manifests.json  netpolicy.json
packages.json  receipt.json  recovery.json  self-status.json  ss.txt
```

Anything else is refused with the list named (`support.rs:167`). The cap is
8 MiB, enforced per member and again on the archive (`support.rs:31`,
`support.rs:283`).

**Exclusions, with the reason written into `bundle.json`** so a reader can see
what was deliberately left out (`support.rs:51`): owner data (`data/`), owner
configuration and credentials (`config.json`), full logs (`logs/`), raw
audit/log lines and source provenance (`audit/*.log`, `audit/sources.jsonl` —
superseded by the digest-only `manifests.json`), queued bundle paths and staged
payloads (`jobs/`), pre-change file copies (`backups/`), signing keys
(`trust/`), sockets and process records (`run/`), in-flight transaction scratch
(`state/transactions/`) and cached repository content (`state/sources/cache/`).
Owner data, credentials, Wi-Fi and SSH keys and environment dumps have no path
into a bundle at all.

Values under sensitive key fragments (`password`, `passphrase`, `secret`,
`token`, `psk`, `wifi_key*`, `private_key*`, `credential`, `authorization`,
`api_key`) are replaced with `<redacted>` and counted (`support.rs:104`).
`manifests.json` carries digests and counts only (`support.rs:406`). `ss.txt` is
`ss -tulpn`, truncated at 256 KiB, with a missing `ss` recorded rather than
faked (`support.rs:433`).

The archive is written to `<out>.tmp-<pid>` mode `0600`, fsynced and renamed; a
failure removes the temp (`support.rs:296`). Output inside `data/`, `logs/`,
`audit/`, `jobs/`, `backups/`, `trust/`, `state/`, `run/`, over a symlink, or
with `..` is refused (`support.rs:190`). The loopback manager route
`POST /logs/dump` (docs/25 §2.8) writes the same redacted allowlisted bundle
under `/rw_data/scourge/support/scourge-support-<stamp>.tar.gz` and returns
its path, byte count, sha256, entry count and redaction count; it has no
non-redacted mode.

Tests: `support.rs:587`; `scourge-core/tests/ops.rs:193` (seeded owner note,
passphrase, token and SSH key absent from the archive bytes), `ops.rs:255`
(over-cap fails and leaves nothing), `ops.rs:333` (output into owner data
refused); `packages/manager/tests/test_support_bundle.sh:64` (`entries=10`, tar
listing, `bundle.json` names the exclusions, `recovery.json` carries the
degraded reason).

## 3. Health and readiness

There are three different things, and they are not interchangeable.

| Surface | What it is | Where |
|---|---|---|
| `GET /health` on `127.0.0.1:8094` | the health document | `scourged/src/lib.rs:2094` |
| `GET /v1/health` on the control socket | registration-correctness probe | `scourged/src/lib.rs:1706` |
| `scourge-launch --ready` | the readiness probe behind the upgrade fence | `scourged/src/lib.rs:1149` |
| `scourge-pkg self healthcheck` | commits or reverts a handoff | `scourged/src/lib.rs:1124` |

The `/health` document is
`{ok, version, package_mode, state_revision, recovery, recovery_attempts,
repair, pending_transaction, fence, audit}` (`support.rs:337`). `ok` is false
when a recovery marker or a pending transaction exists; `fence` and `audit` are
reported as separate fields rather than folded into `ok` (`support.rs:339`).
The route answers **200 even when `ok` is false** — there is no 503 path, so a
monitor must parse the body (`scourged/src/lib.rs:2094`; asserted in
`scourged/src/lib.rs:2701`).

Readiness is deliberately not an endpoint. `scourge-launch --ready` prints the
`Probe` JSON (`ready`, `generation`, `step`, `handoff_id`, `degraded`, `reason`)
and exits 0 ready / 2 not ready (`scourged/src/lib.rs:1149`). It is not ready
when the selector and the journal disagree, when the selected tree fails
re-verification, or when a degraded record names that tree
(`scourge-core/src/upgrade.rs:621`). This is the probe the healthcheck counts —
docs/30 §4.1 has the handoff rules.

The control socket `/run/scourge/control.sock` is mode `0600` and only answers
its owner (`scourge-core/src/control.rs:36`).

## 4. Where the logs are

| Path | Producer | Bound |
|---|---|---|
| `logs/<source>.log` | `scourge-logd` datagrams | 1 MiB per source, 8 MiB total |
| `state/audit/events.jsonl` | the operation trail | 4 MiB, one `.1` |
| `state/audit.status` | `audit-degraded` | one small JSON |
| `audit/lock.log` | stale `install.lock` owner | 256 KiB, one rotation |
| `audit/control.log` | control accept/redeem | 256 KiB, one rotation |

`scourge-logd` defaults to socket `/run/scourge/log.sock` and directory
`/rw_data/scourge/logs`, passing 1 MiB and 8 MiB as above
(`packages/manager/crates/scourge-logd/src/main.rs:213`). Each source file is
named after the sanitised source, keeps one `.log.1` generation, opens append
mode `0640` and flushes — it does not fsync (`scourge-logd/src/main.rs:136`).
The total cap is re-scanned on every write: `.1` files are deleted oldest-first,
then an active `.log` is truncated (`scourge-logd/src/main.rs:155`). Per-source
rate limit is 200 records/s, drops are counted and then noted as a `warn` line;
messages are truncated at 8192 bytes (`scourge-logd/src/main.rs:96`).

`GET /logs?source=<name>&lines=N` tails one file, capped at 2000 lines, and
rejects a source name that is not `[A-Za-z0-9_-]` (`scourged/src/lib.rs:2462`).

The bounded side logs use `append_bounded` with a 256 KiB cap, one rotation and
`sync_data` but no parent-directory fsync (`scourge-core/src/util.rs:519`),
consistent with being diagnostic rather than evidential.

Package daemons keep their own runtime surfaces outside the manager log sink:
`battery_daemon` keeps `/rw_data/battery/daemon.log`, `status.json`, feature
stats under `/rw_data/battery/stats` and curve logs under
`/log_data/scourge/battery`; its `/status` gates `ok` on fresh feed telemetry
(`feed_missing`/`feed_stale`/`invalid`, with `telemetry_reason` and
`blocked_reason`). `power-telemetryd` writes no logs or status files
and exposes loopback `GET :8098/status|/snapshot`; `abrp-forwarder` writes no
log, exposes loopback `GET :8099/status` for queue/coverage, writes
`/log_data/scourge/abrp/metrics.json` on driving-session ends/shutdown and
appends spool segments under `/log_data/scourge/abrp/spool` only while
draining is blocked (default cap 25 MiB).  Only the owner config at
`/rw_data/abrp/config.json` stays on `/rw_data`.
See `docs/35-power-telemetry.md` and `docs/36-abrp-forwarder.md`.

## 5. Backups, retention and space

**Per-file backups.** Before overwriting a managed file the transaction writes
`backups/<package>/<txn>/NNN-<basename>`, with `pre-backup`/`post-backup` crash
points (`scourge-core/src/state.rs:942`,
`scourge-core/src/transaction.rs:3285`). Rollback restores each file and
verifies the planned sha256 (`transaction.rs:3830`).

**Retention is one generation per package.** After commit,
`retain = plan.removable && !removing` (`transaction.rs:3578`). When the plan is
not retained, that transaction's backup directory is deleted; otherwise other
backup directories for the package that the receipt does not reference are
pruned (`transaction.rs:3791`, `transaction.rs:1015`). Removing a package drops
its whole backup tree (`transaction.rs:4361`), and recovery mirrors both cases
so the post-recovery state matches the natural end state
(`transaction.rs:4037`).

**Space is checked before, not enforced during.** Each plan checks free bytes
and free inodes per filesystem and refuses when the projected backup total
exceeds `max_total_backup_bytes` (`transaction.rs:2924`). The limits are
`max_payload_file_bytes`, `max_total_backup_bytes` and
`free_space_margin_bytes` (`scourge-core/src/gates.rs:54`). Their source values
are in `tools/gen_update_gates.py:153-157`, which generates the gitignored
`config/update_gates.json` copied into the manager build; the generated table
is what the manager embeds. See
[`docs/38-installation-and-migration.md`](38-installation-and-migration.md)
§2.1 for the clean-checkout generation step.

**The manager keeps no previous-generation backup.** `self apply` deletes only
an unpublished candidate; a previous generation is reverted by moving the
selector back, which is why `self rollback` needs the old tree still on disk
(`scourge-core/src/upgrade.rs:634`, `scourge-core/src/manager.rs:1115`).
Switch history is bounded at 32 entries (`manager.rs:112`).

## 6. What is not implemented

Target work, stated so it is not mistaken for behavior:

- **No filesystem quota.** Space is a pre-flight `statvfs` check
  (`scourge-core/src/util.rs:304`); there is no project quota, no `EDQUOT`
  handling, and no per-package ceiling.
- **No GC of transaction directories.** Commit writes `complete` and clears
  `pending` but never removes `state/transactions/<txn>`
  (`transaction.rs:3783`), and `recover` only visits directories that still
  carry `pending` (`transaction.rs:4008`). There is no `gc`/`prune` subcommand.
- **No pruning of old manager generations** under `state/versions/`; only a
  same-id leftover is replaced before the rename (`manager.rs:935`).
- **Log retention config is not wired.** `Config` carries `log_max_bytes` and
  `log_total_max_bytes` (`state.rs:334`) and validates them, but
  `scourge-logd` never loads `Config` — it uses its own defaults
  (`scourge-logd/src/main.rs:215`). Changing the config does not change
  retention.
- **No compression and no transport.** The bundle is a stored-block tar.gz
  (`support.rs:8`); nothing uploads it. `support bundle` takes only `--out`.
- **No route called `/ready`.** The healthcheck unit's comment refers to a
  `/ready` probe; the probe is the `scourge-launch --ready` binary (§3), and no
  such route exists (`scourged/src/lib.rs:2094`).
- **No car evidence.** Every test cited here is host or VM. Nothing in this
  document is car-validated.

## 7. Recovery runbook

Symptom → command → expected output. Every command runs on the unit; replace
nothing and add no flag — there is no `--force`.

### 7.1 A mutation is refused with exit 17

Symptom: `transaction-pending: …; repair with scourge-pkg recover`, or HTTP 409
with `"error":"transaction-pending"`.

```
scourge-pkg recover
```

Expected on success: one line per repaired transaction. A `replay=` line follows
only when the handoff was **not** idle — the text output suppresses it
otherwise, so `replay=idle …` never appears on the terminal
(`scourged/src/lib.rs:782`):

```
<txn>: committed, registry republished
```

When there is nothing pending and no handoff to replay, exactly:

```
nothing to recover
```

`recover` clears `state/recovery.marker` only after it re-checks that nothing
is still pending (`transaction.rs:3987`). If the **transaction repair** fails,
`recover` exits non-zero with the marker still there — go to 7.2. A non-zero
exit from the replay half is different: the marker has already been cleared and
the fence is still held — go to 7.3.

### 7.2 A mutation is refused with exit 18 (`recovery-required`)

Symptom: `recovery-required: recovery attempt N did not complete (boot …, …):
<reason>`.

```
cat /rw_data/scourge/state/recovery.marker
scourge-pkg recover
```

Expected: the marker is JSON `{reason, txn_id, attempts, started_at, boot_id}`
(`guard.rs:275`). A successful `recover` removes the file; `cat` then fails with
"No such file or directory", which is the success signal. When the **transaction
repair** fails, `recover` rewrites the marker with `attempts` incremented — a
rising count means the repair is not converging, and the reason names the
failing check (a missing backup, a malformed journal line, a refused unit). If
the marker is already gone when `recover` fails, the failure came from the
replay half, not the repair: go to 7.3.

### 7.3 A mutation is refused with exit 18 (`upgrade-fenced`)

Symptom: `upgrade-fenced: an upgrade to generation <id> is fenced at step
<step> (handoff …, boot …); only a healthy generation releases it`.

```
scourge-pkg self status --json
scourge-launch --ready
scourge-pkg recover
```

Expected: `self status` shows `fence: true`, the journal step and any
`degraded` record; it needs no mutation lock and works during a fence
(`manager.rs:1115`). `--ready` prints the probe JSON and exits 0 when the
selector names a verifying tree — the probe does not consult the fence, so a
`renamed` handoff awaiting its healthcheck still reports `"ready":true` and exit
0. It exits 2 only when the probe's own checks fail: selector and journal
disagree (`upgrade.rs:595`), the tree does not verify, a degraded record names
the tree being probed, or the factory tree is running after another
generation's revert (`upgrade.rs:613`). `recover` then resolves the handoff per
docs/30 §3.3: a fence at `fence`/`drained`/unmoved `rename-intent` prints
`replay=previous generation=<id> step=<step>` and clears the fence; a renamed
handoff with no matching healthy record prints
`replay=candidate generation=<id> step=renamed attempts=1/3` and **leaves the
fence held** — that one is cleared by 7.4, not by retrying and not by editing
files.

### 7.4 The manager did not come up healthy after an update

```
scourge-pkg self healthcheck
```

Expected on a good handoff: exit 0 and

```
health=committed generation=<id> step=released
```

On a bad one: exit 2 and `health=waiting generation=<id> step=renamed
attempts=<n>/3 reason=<mismatch>`. The third attempt prints
`health=reverted generation=factory step=released` and writes
`state/manager/degraded.json` naming the reason. To go back deliberately rather
than by attempt budget:

```
scourge-pkg self rollback --approve
```

Both `self healthcheck` and `self rollback` take the selector guard, so they
stay usable while the fence is held (`upgrade.rs:376`).

### 7.5 The manager is on the factory tree and nobody knows why

```
scourge-pkg self status --json
```

Expected: `selection: "factory"`, a `degraded` object with `generation`,
`reason`, `boot_id` and `attempts`, and `fallback_reason` when the selector is
missing (`manager.rs:1115`). The degraded record is history about that one
generation: installing a newer, verified generation clears it, and it does not
block a different generation from committing (`upgrade.rs:434`,
`manager_upgrade.rs:370`).

### 7.6 A receipt says `audit: degraded`

Symptom: `self status` prints `audit=degraded audit_transaction=… audit_reason=…`
or `/health` reports `"audit":"degraded"`.

```
scourge-pkg audit --limit 20
```

Expected, after the event lines:

```
count=<n> valid=<n> skipped=<n> status=degraded
degraded_transaction=<txn> degraded_reason=<reason>
```

The commit stands — the package is installed. The trail is missing that one
outcome, and the next successful `apply`/`remove`/`transfer` appends an outcome
and returns the status to `ok` (`audit.rs:234`). Other mutators write no
outcome (§1), so they will not clear it. Nothing needs repairing, and there is
no command to clear it early.

### 7.7 An unexpected line in the trail

```
scourge-pkg audit --json
```

Expected: `{schema, status, degraded, count, valid, skipped, interrupted,
events}` (`audit.rs:357`). `skipped > 0` means malformed lines were counted and
ignored, with a stderr warning naming `state/audit/events.jsonl`. `interrupted`
counts intents with no outcome — the crash signal from §1. Treat a non-zero
`interrupted` together with a clean `skipped` as evidence of an interrupted
mutation, and run 7.1.

### 7.8 Collecting evidence for someone else

```
scourge-pkg support bundle --out /tmp/scourge-support.tar.gz
```

Expected: six header lines then one line per member —

```
bundle=/tmp/scourge-support.tar.gz
bytes=<n>
sha256=<hex>
cap=8388608
entries=10
redactions=<n>
  audit.json <bytes>
  …
```

`entries=10` is the full allowlist; fewer means a producer was unavailable. No
owner data, credential, key or full log is in the archive (§2), so it can be
handed over. Verify it independently with `tar tzf` against the allowlist before
sharing.
