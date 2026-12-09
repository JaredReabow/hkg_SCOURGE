# Slice task card

One page per implementation slice. The card is what gets reviewed once; the
code follows immediately. Keep `main`'s plan/spec as background reference, not
as a per-slice gate.

Copy this file to the local plan directory under `cards/<lane>-<slice>.md`
(gitignored, outside the repo) and fill every field. A card with an empty
field is not ready.

## Identity

- Lane: `<manager | sources | netpolicy | ops | clean-image | packages | ui>`
- Slice: `<short name>`
- Branch / base: `<branch>` off `<commit>`
- Owner: `<vibe session or agent>`

## Goal

One sentence: what is true after this slice that is false now.

## Non-goals

What this slice explicitly does not do (so the reviewer does not ask for it).

## Files

Exact paths expected to change. Anything outside this list needs a note in the
card or it is out of scope.

## Behaviour

- Inputs and outputs (CLI/API/JSON shapes).
- Failure modes and their codes (exit/HTTP), especially fail-closed paths.
- Crash/ordering guarantees touched.

## Tests

Commands with expected results. Every `PASS` line must be backed by a command
that can fail.

```sh
# example
sh packages/manager/scripts/test.sh          # N tests, 0 failed
```

## Acceptance

Checklist the reviewer verifies. Include at least one negative case that would
fail if the feature were removed.

## Rollback

How to undo this slice if it misbehaves (revert commit, flag, migration).

## Review focus

Where the risk is: crash ordering, security boundary, test adequacy, or
overclaim. The independent reviewer judges these; `scripts/review_preflight.sh`
covers the mechanical matrix.
