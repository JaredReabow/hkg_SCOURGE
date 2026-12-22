# 30 — Recovery contract: the mutation guard, journal replay and factory fallback

TARGET: Ioniq 5 Gen5W_L (Linux x86-64), firmware `NE_E.EUR.S5W_L.001.001.260128` (EU).

**Status: implemented and host/VM-tested, not car-validated.** Every claim
below is backed by the code path named with it, and by a test that runs on the
host or in the VM. Nothing here has run on the car, the manager's systemd
restart has never executed against a real unit set, and the recovery units
ship as inventory only (§8). Treat this as the contract the implementation
already enforces, not as evidence that a car recovers.

The manager-first build/install/verify/rollback runbook and the migration
decision matrix are in
[`docs/38-installation-and-migration.md`](38-installation-and-migration.md);
the symptom → command day-2 recovery runbook is [`docs/31`](31-operations.md)
§7. This contract remains authoritative for the guard, journal, fence,
readiness, boot attempts and factory fallback. Never clear a marker, fence,
journal or pending transaction by hand, and never assume a generic package
rollback restores manager state or that a new image has automatic A/B
fallback.

Paths are relative to `packages/manager/crates/` unless stated otherwise. The
state root defaults to `/rw_data/scourge` (`scourge-core/src/state.rs:24`).

## 1. One mutation guard

Every mutating surface that touches installed state — apply, remove, adoption,
config, layout rebuild, service control, job accept/execute and transfer — takes
the guard exactly once and passes it down. The source lanes are deliberately
outside it: a pin is discovery state, not installed state, and it is guarded by
its own `state/sources.lock.flock` (§1 note). The guard owns
`state/install.lock` (`scourge-core/src/state.rs:88`); no inner caller may take
it again, because `flock` on a second descriptor in the same process fails
rather than nesting
(`scourge-core/src/guard.rs:6`). Structural tests enforce that: only `guard.rs`
writes the marker or calls `paths.lock()`, with `scourged/src/lib.rs` included
in the scan (`guard.rs:757`).

Three acquisition modes, deliberately different:

| Mode | Entry point | Skips the mutatability check | Used by |
|---|---|---|---|
| normal | `MutationGuard::acquire` (`guard.rs:359`) | no | every package/job/layout mutator, plus `self install` and `self apply` |
| recovery | `MutationGuard::acquire_recovery` (`guard.rs:367`) | yes | `recover` |
| selector | `MutationGuard::acquire_selector` (`guard.rs:376`) | yes | `self rollback`, `self healthcheck`, journal replay |

`self apply` is deliberately *not* on that list: it takes the normal guard as
`MutationGuard::acquire(paths, "self-apply")` (`scourged/src/lib.rs:1097`),
because a switch must be refused while a fence or a marker is held. `self
status` takes no lock at all (`scourged/src/lib.rs:925`).

The source lanes are a third case: `source add` writes the index with no lock,
and `source switch`/`reset` serialise on `state/sources.lock.flock`
(`scourge-core/src/source.rs:971`), never on `state/install.lock`. A source pin
therefore neither blocks a package mutation nor is blocked by one.

`acquire` takes the flock, then checks (recovery marker → fence → pending
transaction, in that order) before the caller touches anything
(`guard.rs:422`). Refusal order is intentional: a failed recovery outranks a
pending transaction, because the pending one may be exactly what recovery could
not finish (`guard.rs:423`).

### 1.1 `install.lock` and boot-id ownership

A PID alone is not ownership: after a reboot the same PID belongs to an
unrelated process, so the boot id is the ownership token
(`guard.rs:143`, `state.rs:181`). The holder writes
`state/install.lock.owner` as `{pid, boot_id, started_at, operation}`
(`guard.rs:147`, `guard.rs:193`).

- A second acquisition while the lock is held fails and names the holder; it is
  never stolen (`guard.rs:531`, `guard.rs:637`, `scourge-core/tests/selfprotect.rs:455`).
- A record left by an earlier holder is *reported*, not trusted: it is appended
  to `audit/lock.log` as `lock-owner-override … same_boot=<bool>
  current_boot=<id> operation=<op>` (`guard.rs:399`), and the guard exposes it
  as `stale_owner()` (`guard.rs:505`). A live PID in a stale record still does
  not make it the owner (`guard.rs:650`,
  `scourge-core/tests/selfprotect.rs:422`).
- `Drop` removes only the record it wrote. A record that is not ours is
  evidence, and deleting it would hide an interrupted holder
  (`guard.rs:518`).

### 1.2 `pending.lock` and the pending marker

`pending.lock` is the durable ownership record of an in-flight transaction; it
names the boot that started it (`guard.rs:222`). `mark_pending` writes and
fsyncs the record *before* the `pending` marker (`guard.rs:243`), so a crash
between the two writes leaves a harmless orphan record rather than a marker
with no owner (`guard.rs:717`). `clear_pending` removes both, and callers do it
only after the completion or rollback marker is fsynced (`guard.rs:262`).

A transaction directory with `pending` and no `complete` is what the guard
refuses on (`guard.rs:476`); recovery is the only path that clears it.

## 2. Refusals: exit 17, exit 18, HTTP 409

Three stable, machine-readable conditions (`guard.rs:37`):

| Code | Exit | HTTP | Meaning |
|---|---|---|---|
| `transaction-pending` | 17 | 409 | a transaction started and never finished; `recover` first |
| `recovery-required` | 18 | 409 | a recovery attempt ran and did not verify; `state/recovery.marker` records why |
| `upgrade-fenced` | 18 | 409 | a manager handoff is not healthy yet; `state/upgrade.fence` is held |

The refusal carries `repair: scourge-pkg recover` and the exit code in the HTTP
body (`guard.rs:137`), and the CLI prints the same repair line
(`scourged/src/lib.rs:140`). There is no `--force`: `recovery.marker` is
written when recovery starts and removed only after recovery verifies success —
never at startup, never by a mutator (`guard.rs:22`).

Two honest caveats: exit 18 is also the generic manager refusal
(`scourge-core/src/manager.rs:115`), so a script must read the message, not
just the code. And exit 17/18 both refuse *before* any effect, which is what
`scourge-core/tests/selfprotect.rs:274` asserts (nothing mutated).

## 3. `recover`

```
scourge-pkg recover [--json]
```

Repair order is fixed: the pending transaction first, then the manager handoff
(`scourged/src/lib.rs:769`). The replay runs under the selector guard, so it
never races a mutator. It is the only path *inside `recover`* that clears a
fence (`scourged/src/lib.rs:775`); `self healthcheck` also clears one, by
committing the handoff (§4.1).

### 3.1 Marker lifecycle

`recover` takes the guard in recovery mode, writes `state/recovery.marker`, runs
the repair, and then (`scourge-core/src/transaction.rs:3967`):

- on success: re-checks that nothing is still pending, clears the marker, and
  only then returns (`transaction.rs:3987`);
- on failure: keeps the marker with the reason in it, so every later mutation
  is refused until a recovery verifies (`transaction.rs:3999`).

Attempts accumulate across restarts, so a repeatedly failing repair is visible
(`guard.rs:307`). There is no command that clears the marker without verifying:
`clear` has exactly one caller, the verified-success path (`guard.rs:327`).

Tests: a failed recovery blocks every mutator and keeps its reason
(`scourge-core/tests/selfprotect.rs:334`); a verified one clears the marker and
unblocks mutations (`selfprotect.rs:376`); the marker outranks a fence
(`scourge-core/tests/manager_upgrade.rs:646`).

### 3.2 Transaction replay states

Inside `recover_inner` (`transaction.rs:4006`), for each transaction directory
that carries `pending`:

| Observed | Action |
|---|---|
| `complete` exists | clear the pending marker, done |
| `adoption.json` exists | hand to the adoption recovery path |
| a committed receipt (`status == "ok"`) | republish registry + layout, write `complete`, clear pending |
| anything else | roll back from the recorded backups, verifying each planned sha256 |

A crash between the pending marker and the journal create leaves no journal at
all; that is an empty journal, not a stuck state (`transaction.rs:4054`). A
missing backup, a malformed journal line and malformed `services.json` are all
refusals, not best-effort repairs (`transaction.rs:5087`, `:5111`, `:5129`).

### 3.3 Handoff replay states

After the transaction repair, `upgrade::replay` resolves an interrupted
handoff (`scourge-core/src/upgrade.rs:708`). The `state` field is the stable
spelling scripts act on:

| State | When | Effect |
|---|---|---|
| `idle` | no journal | nothing touched, "no upgrade journal" |
| `idle` | journal but no fence | nothing touched, "the selector is the truth" |
| `previous` | fenced at `fence` or `drained` | previous generation stands, fence cleared |
| `previous` | `rename-intent` and the selector never moved | previous generation stands, fence cleared |
| `candidate` | renamed, no matching healthy record, attempts left | attempt counted, fence stays held for the healthcheck |
| `committed` | renamed, healthy record matches generation + handoff id | fence cleared, attempts and degraded cleared |
| `reverted` | candidate no longer verifies, or 3 failed boots | previous generation or factory tree, degraded recorded |
| refusal `journal-replay` (18) | `rename-intent` and the selector names neither side | names the step, nothing touched |

The unresolvable case is a stop, not an improvisation: it is refused with exit
18 and the step name (`upgrade.rs:769`,
`scourge-core/tests/manager_upgrade.rs:498`). Shell coverage of the replay
output shape lives in `packages/manager/tests/test_manager_upgrade.sh:228`
(candidate deleted after the rename → `replay=reverted`,
`generation=0.7.0+build-b`, i.e. the previous generation was restored) and
`:315` (fence before the rename → text `replay=previous generation=factory
step=fence`). The JSON `state`/`step`/`attempt` assertions are a separate case
at `:324`: `recover --json` reports `state=candidate`, `step=renamed` and a
non-null `attempt`.

## 4. Upgrade journal, fence, readiness and boot attempts

```text
state/upgrade.fence                     present while a handoff is unverified
state/manager/journal.json              {step,generation,prev_generation,boot_id,handoff_id}
state/manager/health.json               {generation,handoff_id,boot_id,verdict}
state/manager/degraded.json             why a handoff fell back
state/manager/boot-attempts/<gen>/<boot_id>
```

(`scourge-core/src/upgrade.rs:5`, `scourge-core/src/state.rs:147`.)

A handoff is one `rename(2)` of the selector, and the journal is the crash
contract around it. Every step is rewritten and fsynced: `fence`, `drained`,
`rename-intent` (written **before** the rename), `renamed` (after it),
`released` (`upgrade.rs:75`, `upgrade.rs:345`). The fence file's presence is
the truth; its body is what a refusal and `recover` quote, so a fence written
without a journal still blocks (`upgrade.rs:120`).

`self apply` publishes the candidate, writes the journal, opens the fence,
refuses a non-empty job queue (exit 3, fence closed, published tree removed),
then renames and leaves the fence held for the healthcheck
(`upgrade.rs:864`). It releases the mutation lock before any service is
restarted, because a restart must never wait on a lock a dying process still
holds (`upgrade.rs:947`).

### 4.1 Readiness is a local probe, not an endpoint

`scourge-launch --ready` prints the `Probe` JSON and exits 0 ready / 2 not ready
(`scourged/src/lib.rs:1149`). `Probe { ready, generation, step, handoff_id,
degraded, reason }` (`upgrade.rs:181`), and `ready = verified &&
reason.is_empty()` (`upgrade.rs:621`) where `verified` is a hash re-verification
of the selected tree. It is not ready when the selector and the journal
disagree, when the tree fails verification, when a degraded record names the
tree being probed, or when the factory tree is running after another
generation's revert (`upgrade.rs:613`).

`self healthcheck` (`scourged/src/lib.rs:1124`) is the only writer of
`state/manager/health.json` (`upgrade.rs:986`). It commits only when the probe
is ready, the selector names the handoff's generation, and the probe's
generation matches; exit 0 committed / 2 degraded (`upgrade.rs:257`).

It is **not** the only releaser of the fence. `upgrade::replay` also commits and
closes the fence when a healthy record already matches the journal, without
writing a new record (`upgrade.rs:820`, `upgrade.rs:671`), and a journal already
at `released` has its stale fence cleared on replay (`upgrade.rs:789`).
`healthcheck` is the only path that *mints* the record a later replay relies on.

### 4.2 Boot attempts

Retries are boot-only. `record_attempt` creates one marker per (generation,
boot id) with `create_new`, so a unit that restarts inside one boot cannot
spend a second attempt, and a fork that dies before `exec` still counts
(`upgrade.rs:464`). `ATTEMPT_LIMIT` is 3 (`upgrade.rs:56`). A third failed boot
reverts that generation to the factory tree; no other generation's counter is
touched (`manager_upgrade.rs:302`, `:348`).

## 5. The degraded record

A fallback writes `state/manager/degraded.json` with the generation, reason,
boot id, attempts and time (`upgrade.rs:420`), and clears that generation's
counters — but not the record, so the owner can still see why the manager is on
the factory tree (`upgrade.rs:152`).

Its semantics are narrow on purpose. A degraded record is history about **one**
generation: it makes the probe not-ready only when it names the tree being
probed, or when the factory tree is running because of it (`upgrade.rs:602`). A
revert of B must never stop a later, valid C from committing
(`manager_upgrade.rs:370`, `:427`).

It is cleared in three places:

- a successful commit (`upgrade.rs:671`);
- `clear_degraded_if_other`, when the selection moved to a different generation
  — a record that names the *selected* generation is kept because it is why
  that tree is on probation (`upgrade.rs:434`);
- `self apply` also clears it when a new, verified handoff supersedes the last
  revert; a cleanup failure is a warning, never fatal (`upgrade.rs:899`).

## 6. Factory fallback

Two reverts, deliberately different (`upgrade.rs:630`):

- **a bad copy** — the candidate no longer verifies after the rename, so the
  previous generation stands if it validates, and degraded names the candidate
  (`upgrade.rs:634`);
- **the update itself failing** — three boots that never report healthy send
  the unit to the image-baked factory tree: the selector is dropped
  (`upgrade.rs:649`), and the generation id reported is `factory`
  (`upgrade.rs:58`).

The factory binaries live outside the selector at
`/app/share/scourge/factory` (`scourge-core/src/manager.rs:380`), which is why a
broken generation cannot stop its own repair. `self rollback` returns the
selector to the previous verified generation and stays reachable while a fence
or marker exists by taking the selector guard (`scourged/src/lib.rs:1053`,
`upgrade.rs:376`); `self status` stays reachable for a different reason — it
takes no lock and only reads (`scourged/src/lib.rs:925`,
`scourge-core/src/manager.rs:1115`).

## 7. What this contract does not cover

These are target work, not implemented behavior:

- **systemd-live rotation on a real image.** `upgrade::restart` runs
  `systemctl daemon-reload` plus one `restart` of four fixed units
  (`upgrade.rs:950`, `upgrade.rs:64`), but every test sets `SCOURGE_NO_SYSTEMD=1`
  and asserts `restart=skipped` (`packages/manager/tests/test_manager_upgrade.sh:33`,
  `:151`). No image has executed that path. The binary honours
  `SCOURGE_SYSTEMCTL` for a shim, which is how the unit set is exercised.
- **The recovery units are inventory.** `scourge-recover.service` and
  `scourge-manager-rollback.service` ship with no `[Install]` section and are
  started on demand; `scourge-manager-healthcheck.service` is enabled
  (`WantedBy=multi-user.target`). All three exec the image-baked factory
  `scourge-pkg` (`recover`, `self healthcheck`, `self revert`), never a
  selected generation. The healthcheck probes the manager's loopback
  `/health` (a 200 with `ok:true`) and then requires the process holding the
  listening socket to be the selected generation's `scourged` (or the
  factory's), compared through `/proc/<pid>/exe`; `SCOURGE_NO_SYSTEMD=1`
  keeps the local-only probe for disposable roots.
- **Adoption restore ordering (WIP).** A removal restores the captured owner
  links and SMACK labels inside the remove transaction, before the legacy unit
  can start and before the installed record is dropped, and fsyncs each
  recreated link. The label/link changes are not themselves journaled as an
  undo record: if a step after them fails, the transaction rollback restores
  the receipts and managed files, but a partially or completely relabelled or
  relinked host tree is not automatically reverted. The receipt stays in place so the owner
  can retry rather than losing the restore point.
- **No unit-set model.** Release 1 keeps the unit set image-fixed: a candidate
  that adds, drops or renames a unit is refused, and no switch rewrites a unit
  file (`scourged/src/lib.rs:104`). There is no dynamic or per-generation unit
  model.
- **No car.** No step in this document has been executed on the car. All
  evidence above is host-fixture or VM. Nothing here is car-validated, and the
  package-manager apply/repair path remains car-pending (docs/25 §8).
- **Not exercised together.** One `recover` clearing a fence *and* a pending
  transaction in the same run has no dedicated test; the two paths are covered
  separately.

## 8. Claim → evidence

| Claim | Code | Test |
|---|---|---|
| one guard, no double lock | `guard.rs:359`, `guard.rs:380` | `guard.rs:637`, `guard.rs:757` |
| boot id, not PID, is ownership | `guard.rs:147`, `state.rs:181` | `guard.rs:650`, `selfprotect.rs:422` |
| stale owner reported, never stolen | `guard.rs:399`, `guard.rs:505` | `guard.rs:694`, `selfprotect.rs:455` |
| `pending.lock` before `pending` | `guard.rs:243` | `guard.rs:717` |
| exit 17 / 18 / 409 | `guard.rs:37`, `guard.rs:137` | `guard.rs:579`, `guard.rs:609`, `selfprotect.rs:274` |
| marker survives failure, cleared only when verified | `transaction.rs:3967` | `selfprotect.rs:334`, `selfprotect.rs:376` |
| replay states | `upgrade.rs:708` | `manager_upgrade.rs:173`–`:498`, `test_manager_upgrade.sh:228` |
| unresolvable replay refuses | `upgrade.rs:769` | `manager_upgrade.rs:498` |
| fence refuses mutators, repair stays open | `guard.rs:456` | `manager_upgrade.rs:621`, `test_manager_upgrade.sh:176` |
| healthcheck mints the healthy record; replay commits a matching one | `upgrade.rs:986`, `upgrade.rs:820` | `manager_upgrade.rs:596`, `:267`, `test_manager_upgrade.sh:183` |
| one attempt per boot id | `upgrade.rs:464` | `manager_upgrade.rs:244` |
| 3 attempts → factory | `upgrade.rs:634` | `manager_upgrade.rs:302` |
| degraded blocks only its own generation | `upgrade.rs:602` | `manager_upgrade.rs:370`, `:427` |
| readiness probe exits 0/2 | `scourged/src/lib.rs:1149` | `test_manager_upgrade.sh:133` |

Day-2 operations — audit, support bundles, logs, backup retention and the
recovery runbook — are in docs/31.
