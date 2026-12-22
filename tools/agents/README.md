# Agent leaf harness

Concrete commands for running a Mistral Vibe / DeepSeek 1017 leaf under an
orchestrator. The rules behind them are in
[`review-and-routing.md`](review-and-routing.md).

## Prepare a lane

```sh
scripts/run_leaf.sh --prepare \
  --lane l1-round2 \
  --repo . \
  --base main \
  --worktree ../battery-l1-round2
```

This creates the branch/worktree if missing, links **only**
`third_party/rust`, copies the local gate table when present, and prints the
worktree, branch and head. It refuses a worktree inside the repository, a
missing `third_party/rust`, and a path that is not a git worktree. It does not
start a leaf.

`LEAF_THIRD_PARTY_RUST` selects the rust toolchain/vendor tree; the default is
the repository's own `third_party/rust`.

## Run a leaf

```sh
scripts/run_leaf.sh \
  --lane l1-round2 \
  --worktree ../battery-l1-round2 \
  --prompt /tmp/opencode/lane-L1-round2.md \
  --max-turns 200 --time-limit 5400
```

The wrapper:

- closes stdin, runs the leaf in its own session (`setsid`, so there is no
  controlling terminal), and disables interactive auth (`GIT_ASKPASS`,
  `SSH_ASKPASS`, `SUDO_ASKPASS`, `DEBIAN_FRONTEND`);
- defaults `SCOURGE_NO_SYSTEMD=1` for the leaf process. This only affects code
  that honours the variable; a test that needs service behavior must set its
  own fake `SCOURGE_SYSTEMCTL` (and most fixtures clear the ambient value first);
- defaults `TMPDIR=/tmp` (tmpfs), avoiding the btrfs `f_favail=0` false
  "no inodes" refusal in the manager preflight;
- pins the Vibe 3.2.1 binary and the DeepSeek 1017 model alias, so a shim
  update cannot silently change the harness;
- streams output to `stream.log` and writes `meta.env` (lane, head, model,
  start/finish, exit) plus Vibe's `export.json`;
- keys **one lock by canonical worktree path**, not by run directory, so a
  second leaf in the same tree always refuses with exit 3;
- exits `4` when the leaf hits its time limit, so that is distinguishable from
  a lock refusal.

## Check on a leaf

```sh
scripts/run_leaf.sh --worktree ../battery-l1-round2 --status
tail -f /tmp/opencode/leaves/state/<key>/current/stream.log
```

`--status` prints the state directory, the absolute `current` run path, and one
of: `running pid=…`, `busy (a leaf is starting)` while a lock exists but no pid
is written yet, `orphaned leaf session pid=… is still running; do not clear the lock`
when the wrapper died without stopping its leaf (SIGKILL), `stale lock` when no
leaf survives, or `idle`. It needs only `--worktree`. A quiet run is visible immediately in
`stream.log`; do not start a second session to find out whether the first is
working.

## Clear a stale lock

Only after confirming no process is alive:

```sh
rm -rf /tmp/opencode/leaves/state/<key>/lock \
       /tmp/opencode/leaves/state/<key>/leaf.pid
```

## Overrides

| Variable | Default |
|---|---|
| `VIBE_BIN` | `$HOME/.local/share/mistral-vibe/3.2.1/bin/vibe` |
| `VIBE_MODEL` | `deepseek-v4-1-flash-1017` |
| `LEAF_ROOT` | `/tmp/opencode/leaves` |
| `LEAF_REPO` | current git top-level |
| `LEAF_THIRD_PARTY_RUST` | `<repo>/third_party/rust` |

## Reviewer

The independent review is a separate agent, not another leaf. Give it the
checkpoint diff, the standing checklist from `review-and-routing.md`, and a
scratch directory for probes. It returns one batched finding list.

Rule 11 still applies to every agent-made commit: record
`Second-Opinion: <reviewer model> — PASS` in the commit message, using the
DeepSeek V4.1 Flash-Max reviewer identity. If the reviewer is unavailable, ask
the owner; do not substitute silently.

## Destructive steps and supervised runs

The wrapper always closes stdin and runs the leaf in its own session, so Vibe
tool-approval prompts cannot be answered inside it; `--no-auto-approve` stops
the blanket approval but the run will then block or refuse rather than ask.
To supervise tool calls yourself, run Vibe directly in a terminal, not through
this wrapper.

Either way the leaf prompt must forbid destructive external actions
(formatting USB drives, Pi deployment, car writes) and name the exact artifact
to change; the wrapper cannot enforce AGENTS.md rule 8 by itself.

## Exit codes

`0` success, `1` leaf failed, `2` usage, `3` worktree locked, `4` time limit,
`5` prepare failed. Any other Vibe status is passed through unchanged. A wrapper
interrupted by a signal exits with the conventional code and records it in
`meta.env`: `130` INT, `143` TERM, `129` HUP, `138` USR1, `140` USR2.
