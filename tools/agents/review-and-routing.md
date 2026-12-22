# Agent lane routing and review rules

Operating notes for running Mistral Vibe / DeepSeek 1017 leaves under an
orchestrating agent. They encode what cost the most time in the battery
package-platform run: harness stalls, large merge checkpoints, and reviews
spent on documents instead of runtime behavior.

Use `scripts/run_leaf.sh` for every leaf. See `tools/agents/README.md` for the
commands.

## 1. One frozen interface before fan-out

Fan out only across **independent contracts**. If lane B needs a schema or CLI
that lane A is designing, that interface is written and frozen first; otherwise
B builds against a moving target and both lanes block.

Order:

1. Freeze the interface (schema, CLI shape, record fields) in one small
   document/commit.
2. Then run at most one leaf per lane in parallel.
3. One reviewer runs per checkpoint, not per lane.

Cap concurrency at one leaf per lane plus one reviewer. More causes lock
contention and duplicated investigation, not throughput.

## 2. Land small, rebase often

- Commit a lane checkpoint as soon as its own gates pass, even when the next
  round is unfinished. An uncommitted lane that main moves under becomes a
  semantic merge.
- Keep lane branches short-lived. Rebase onto `main` before each round, not at
  the end.
- Prefer 4–6 small rounds over 2 large ones. A round that touches more than
  roughly one contract (path handling, consent, release, VM) is too big.
- Land in dependency order; do not hold a green lane for an unrelated one.

## 3. Review the runtime, not the paperwork

Review effort goes, in order:

1. **Runtime safety**: path escapes, id validation, deletion containment,
   symlinked parents, stale state, old-record compatibility, unvalidated
   external input (unit names, argv, filenames), consent/H1, rollback and crash
   windows.
2. **Data integrity**: hash/size/mode gates, snapshot/restore, atomic writes.
3. **Behavior change**: does this preserve the platform guarantees it claims?
4. **Procedure**: tests actually exercise the bug they name.
5. **Documents**: schemas, prose, claim labels.

Contract JSON Schemas are **advisory/test-only**. The runtime parser is
authoritative. A schema/parser parity drift is Low unless it changes whether a
real manifest or catalog is accepted at runtime. Do not spend a review round on
a documentation schema alone.

## 4. Standing adversarial checklist

Every reviewer runs this against each checkpoint, in addition to reading the
diff. It is cheap and catches the defects that mattered most.

- Malformed ids: `.`, `..`, empty, `a..b`, leading `-`, `/`, absolute paths,
  unicode confusables.
- Path escapes: `..` components, repeated or trailing slashes, URL escapes,
  absolute paths where relative is required, symlinked parents, symlinked
  inventory roots, hardlinks.
- Deletion containment: every `remove_dir_all`/`remove_file` target must be a
  direct child of an owned root after resolution.
- Old records: a receipt, pending record or job written before a new field
  existed. Missing fields must not tighten behavior (for example, an absent
  `enabled` must not actively disable a service).
- Unvalidated input: unit names, process names, ports, filenames, sources,
  restore paths, IDs used in shell or systemd arguments.
- Consent: every destructive step has a current plan id, consent fingerprint,
  per-warning acceptance, and a stale-state refusal with no writes.
- Rollback: failure at each journal boundary, a crash between commit and
  post-commit restoration, and retry after a partial failure.
- Seams: tests must never reach a real `systemctl`, polkit, sudo, mount, or
  network; an ambient `SCOURGE_NO_SYSTEMD=1` must not hide a service assertion.

The reviewer should build small probes (a scratch directory is fine) and
reproduce at least one defect class, not only read.

## 5. Batch findings, then re-review once

- The reviewer returns **one complete list** per checkpoint with severity and
  file:line evidence.
- The implementer fixes the whole list before asking for another review.
- Re-review checks the fixes and looks for regressions; it is not a second
  opinion round.
- A separate, cheap **red-team pass** may run after the correctness review. It
  only tries to break the change (malformed ids, symlinks, stale state, env
  bypass) and reports repros. It does not replace the rule-11 review.

## 6. Harness hygiene

- Run every leaf through `scripts/run_leaf.sh`: closed stdin, its own session,
  interactive auth disabled, pinned Vibe binary and model, streaming output,
  and one lock keyed by the canonical worktree path.
- Keep worktrees lean: link only `third_party/rust`, not the whole dependency
  tree. Large trees make agent startup scan gigabytes before doing any work.
- If a leaf goes quiet, check the run's `stream.log` and `meta.env` instead of
  starting a second session.
- Scope externally-visible work by exact artifact in the prompt: a package
  bundle, a legacy USB payload, and a manual file copy are different methods.
  Naming the artifact prevents a whole wasted round.

## 7. Claims

- Record what actually validated the change: offline, VM, or car.
- No lane claims a stronger validation than its evidence.
- A blocked external step (car, Pi, unavailable toolchain) is reported as a
  blocker, never inferred as success.

## 8. Review verdict recording

Every agent-made commit records the rule-11 verdict in its message:

```
Second-Opinion: <reviewer model> — PASS
```

The reviewer identity is the model, not the provider: either
`deepseek-v4.1-flash#max` or `deepseek v4.1-flash-1017#max`, with or without a
provider prefix. One independent DeepSeek V4.1 Flash-Max review is required;
do not add a second required reviewer. If the reviewer is unavailable, ask the
owner rather than silently substituting. A FAIL is a stop: fix, re-review, and
never land a FAIL-reviewed change.
