#!/bin/sh
# SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
# SPDX-License-Identifier: AGPL-3.0-only
# Run one Mistral Vibe / DeepSeek 1017 "leaf" against one lane worktree.
#
# A leaf that inherits a terminal can stall on a real systemctl/polkit prompt,
# and a second leaf in the same worktree fights the first. This wrapper closes
# stdin, detaches the controlling terminal, neutralises interactive auth, pins
# the Vibe binary and model, streams output, and takes exactly one lock per
# worktree (keyed by the canonical worktree path, not by a run directory).
#
# Usage:
#   scripts/run_leaf.sh --lane L1 --worktree DIR --prompt FILE [options]
#
# Options:
#   --lane NAME          lane label (default: basename of the worktree)
#   --worktree DIR       lane worktree (default: current directory)
#   --prompt FILE        prompt file (required)
#   --model ALIAS        Vibe model alias (default: deepseek-v4-1-flash-1017)
#   --max-turns N        default 200
#   --time-limit SEC     default 3600
#   --output FORMAT      streaming|text (default: streaming)
#   --thinking LEVEL     default max
#   --out DIR            state directory (default: $LEAF_ROOT/state/<worktree>)
#   --prepare            create the worktree/branch from --base if absent, link
#                        only third_party/rust, copy the local gate table, exit
#   --base REV           base revision for --prepare (default: repository HEAD)
#   --repo DIR           repository for --prepare (default: current checkout)
#   --status             print this worktree's run state and exit
#   --no-auto-approve    do not pass --auto-approve/--trust to Vibe
#
# Environment overrides:
#   VIBE_BIN   default: $HOME/.local/share/mistral-vibe/3.2.1/bin/vibe
#   VIBE_MODEL default: deepseek-v4-1-flash-1017
#   LEAF_ROOT  default: /tmp/opencode/leaves
#   LEAF_REPO  default: current git top-level (for --prepare)
#   LEAF_THIRD_PARTY_RUST
#              default: <repo>/third_party/rust
#
# Exit codes: 0 leaf success, 1 leaf failed, 2 usage error, 3 worktree locked,
# 4 leaf hit its time limit, 5 prepare failed. Any other Vibe status is passed
# through unchanged.
set -eu

VIBE_BIN=${VIBE_BIN:-${HOME:-}/.local/share/mistral-vibe/3.2.1/bin/vibe}
VIBE_MODEL=${VIBE_MODEL:-deepseek-v4-1-flash-1017}
LEAF_ROOT=${LEAF_ROOT:-/tmp/opencode/leaves}
LEAF_REPO=${LEAF_REPO:-}

lane=
worktree=
prompt=
model=$VIBE_MODEL
max_turns=200
time_limit=3600
output=streaming
thinking=max
out=
prepare=0
base=
repo=$LEAF_REPO
status=0
auto_approve=1

usage() {
    cat >&2 <<'EOF'
usage: scripts/run_leaf.sh --lane NAME --worktree DIR --prompt FILE [options]

  --lane NAME          lane label (default: basename of the worktree)
  --worktree DIR       lane worktree (default: current directory)
  --prompt FILE        prompt file (required)
  --model ALIAS        Vibe model alias
  --max-turns N        default 200
  --time-limit SEC     default 3600
  --output FORMAT      streaming|text
  --thinking LEVEL     default max
  --out DIR            state directory for this worktree
  --prepare            create the lane worktree and lean third_party link
  --base REV           base revision for --prepare
  --repo DIR           repository for --prepare
  --status             print this worktree's run state
  --no-auto-approve    do not pass --auto-approve/--trust

Exit codes: 0 success, 1 leaf failed, 2 usage, 3 worktree locked,
4 time limit, 5 prepare failed.
EOF
    exit 2
}

need_value() {
    [ "$#" -ge 2 ] || { echo "missing value for $1" >&2; usage; }
}

while [ "$#" -gt 0 ]; do
    case "$1" in
        --lane) need_value "$@"; lane=$2; shift 2 ;;
        --worktree) need_value "$@"; worktree=$2; shift 2 ;;
        --prompt) need_value "$@"; prompt=$2; shift 2 ;;
        --model) need_value "$@"; model=$2; shift 2 ;;
        --max-turns) need_value "$@"; max_turns=$2; shift 2 ;;
        --time-limit) need_value "$@"; time_limit=$2; shift 2 ;;
        --output) need_value "$@"; output=$2; shift 2 ;;
        --thinking) need_value "$@"; thinking=$2; shift 2 ;;
        --out) need_value "$@"; out=$2; shift 2 ;;
        --base) need_value "$@"; base=$2; shift 2 ;;
        --repo) need_value "$@"; repo=$2; shift 2 ;;
        --prepare) prepare=1; shift ;;
        --status) status=1; shift ;;
        --no-auto-approve) auto_approve=0; shift ;;
        -h|--help) usage ;;
        *) echo "unknown argument: $1" >&2; usage ;;
    esac
done

# Absolute, symlink-resolved path for anything compared or hashed.
absolute() {
    case "$1" in
        /*) dir=$1 ;;
        *) dir=$PWD/$1 ;;
    esac
    if [ -d "$dir" ]; then
        (CDPATH= cd -- "$dir" && pwd -P)
        return
    fi
    parent=$(dirname -- "$dir")
    leaf=$(basename -- "$dir")
    if [ -d "$parent" ]; then
        printf '%s/%s\n' "$(CDPATH= cd -- "$parent" && pwd -P)" "$leaf"
    else
        printf '%s/%s\n' "$parent" "$leaf"
    fi
}

repo_top() {
    if [ -n "$repo" ]; then
        repo_dir=$(absolute "$repo")
        git -C "$repo_dir" rev-parse --git-dir >/dev/null 2>&1 || {
            echo "not a git repository: $repo_dir" >&2
            exit 5
        }
        git -C "$repo_dir" rev-parse --show-toplevel
        return
    fi
    git -C "$PWD" rev-parse --show-toplevel 2>/dev/null || {
        echo "not inside a git checkout; pass --repo DIR or set LEAF_REPO" >&2
        exit 5
    }
}

state_dir_for() {
    # One state directory per canonical worktree: a second leaf in the same
    # tree always finds the same lock, whatever --out or the clock says.
    key=$(printf '%s' "$1" | sha256sum | cut -c1-16)
    printf '%s/state/%s\n' "$LEAF_ROOT" "$key"
}

prepare_worktree() {
    repo_dir=$(repo_top)
    worktree=$(absolute "$worktree")
    third_party_rust=${LEAF_THIRD_PARTY_RUST:-$repo_dir/third_party/rust}
    if [ ! -d "$third_party_rust" ]; then
        echo "third_party/rust not found at $third_party_rust" >&2
        echo "fetch it first or set LEAF_THIRD_PARTY_RUST" >&2
        exit 5
    fi
    case "$worktree" in
        "$repo_dir"|"$repo_dir"/*)
            echo "refusing to prepare a lane worktree inside the repository: $worktree" >&2
            exit 5 ;;
    esac
    if [ -n "$base" ]; then
        base_rev=$(git -C "$repo_dir" rev-parse --verify "$base^{commit}") || exit 5
    else
        base_rev=$(git -C "$repo_dir" rev-parse --verify HEAD) || {
            echo "repository has no commits yet: $repo_dir" >&2
            exit 5
        }
    fi
    if [ ! -d "$worktree" ]; then
        mkdir -p "$(dirname -- "$worktree")"
        # A deleted directory can still be registered; clear those records so
        # the re-created lane does not fail with "missing but registered".
        git -C "$repo_dir" worktree prune
        branch="agent/$lane"
        if git -C "$repo_dir" show-ref --quiet --verify "refs/heads/$branch"; then
            git -C "$repo_dir" worktree add "$worktree" "$branch" || exit 5
        else
            git -C "$repo_dir" worktree add -b "$branch" "$worktree" "$base_rev" || exit 5
        fi
    fi
    if ! git -C "$worktree" rev-parse --is-inside-work-tree >/dev/null 2>&1; then
        echo "not a git worktree: $worktree" >&2
        exit 5
    fi
    # A linked worktree has its own toplevel but shares the common git dir;
    # that is the reliable same-repository test.
    wt_common=$(git -C "$worktree" rev-parse --git-common-dir)
    repo_common=$(git -C "$repo_dir" rev-parse --git-common-dir)
    case "$wt_common" in
        /*) ;;
        *) wt_common=$(CDPATH= cd -- "$worktree/$wt_common" && pwd -P) ;;
    esac
    case "$repo_common" in
        /*) ;;
        *) repo_common=$(CDPATH= cd -- "$repo_dir/$repo_common" && pwd -P) ;;
    esac
    if [ "$wt_common" != "$repo_common" ]; then
        echo "worktree $worktree belongs to another repository ($wt_common)" >&2
        exit 5
    fi
    mkdir -p "$worktree/third_party"
    if [ -L "$worktree/third_party/rust" ] && [ ! -d "$worktree/third_party/rust" ]; then
        rm -f "$worktree/third_party/rust"
    fi
    if [ ! -e "$worktree/third_party/rust" ]; then
        ln -s "$third_party_rust" "$worktree/third_party/rust" || exit 5
    fi
    if [ -f "$repo_dir/config/update_gates.json" ]; then
        mkdir -p "$worktree/config"
        cp "$repo_dir/config/update_gates.json" "$worktree/config/update_gates.json"
    else
        echo "note: $repo_dir/config/update_gates.json absent; gate-dependent tests will need it" >&2
    fi
    echo "worktree: $worktree"
    echo "branch:   $(git -C "$worktree" rev-parse --abbrev-ref HEAD)"
    echo "head:     $(git -C "$worktree" rev-parse --short HEAD)"
}

worktree=${worktree:-$PWD}
worktree=$(absolute "$worktree")
lane=${lane:-$(basename "$worktree")}
# The lock always lives in the worktree-keyed state directory, so even a
# caller that passes a different --out cannot start a second leaf here.
lock_root=$(state_dir_for "$worktree")
if [ -n "$out" ]; then
    out=$(absolute "$out")
else
    out=$lock_root
fi

# Any live member of a pid's session (leader gone but a child ignoring TERM).
session_alive() {
    session=$1
    case "$session" in
        ''|*[!0-9]*) return 1 ;;
    esac
    if command -v pgrep >/dev/null 2>&1; then
        pgrep -s "$session" >/dev/null 2>&1
        return
    fi
    kill -0 "-$session" 2>/dev/null
}

show_status() {
    if [ -L "$lock_root/current" ] && [ -d "$lock_root/current" ]; then
        echo "current: $(readlink "$lock_root/current")"
    else
        echo "current: (none)"
    fi
    # A supervised run: the wrapper pid is alive, so this is healthy even
    # though the leaf's own pid file exists for the whole run.
    if [ -f "$lock_root/leaf.pid" ]; then
        pid=$(cat "$lock_root/leaf.pid" 2>/dev/null || true)
        if [ -n "$pid" ] && kill -0 "$pid" 2>/dev/null; then
            echo "running pid=$pid"
            return 0
        fi
    fi
    # The wrapper is gone (SIGKILL): report any surviving session member.
    orphan=
    if [ -f "$lock_root/current/leaf.child.pid" ]; then
        orphan=$(cat "$lock_root/current/leaf.child.pid" 2>/dev/null || true)
        case "$orphan" in
            ''|*[!0-9]*) orphan= ;;
        esac
    fi
    if [ -n "$orphan" ] && session_alive "$orphan"; then
        echo "orphaned leaf session pid=$orphan is still running; do not clear the lock"
        return 0
    fi
    if [ -f "$lock_root/leaf.pid" ]; then
        pid=$(cat "$lock_root/leaf.pid" 2>/dev/null || true)
        # The wrapper may write its pid a moment after the lock; re-test the
        # value just read so a fresh start is never reported as stale.
        if [ -n "$pid" ] && kill -0 "$pid" 2>/dev/null; then
            echo "running pid=$pid"
            return 0
        fi
        if [ -d "$lock_root/lock" ]; then
            if [ -z "$pid" ]; then
                echo "busy (a leaf is starting)"
            else
                echo "stale lock (pid $pid is not alive; clear $lock_root/lock and $lock_root/leaf.pid)"
            fi
        else
            echo "stale pid file (pid ${pid:-missing} is not alive; remove $lock_root/leaf.pid)"
        fi
        return 0
    fi
    if [ -d "$lock_root/lock" ]; then
        echo "busy (a leaf is starting)"
        return 0
    fi
    echo "idle"
}

if [ "$status" = 1 ]; then
    echo "state: $lock_root"
    show_status
    exit 0
fi

if [ "$prepare" = 1 ]; then
    prepare_worktree
    exit 0
fi

[ -d "$worktree" ] || { echo "worktree not found: $worktree" >&2; exit 2; }
[ -n "$prompt" ] || { echo "--prompt is required" >&2; usage; }
[ -f "$prompt" ] || { echo "prompt file not found: $prompt" >&2; exit 2; }
[ -x "$VIBE_BIN" ] || { echo "vibe binary not executable: $VIBE_BIN" >&2; exit 2; }

mkdir -p "$lock_root"
run=$out/runs/$(date -u +%Y%m%dT%H%M%SZ)-$$
if ! mkdir "$lock_root/lock" 2>/dev/null; then
    if [ -f "$lock_root/leaf.pid" ]; then
        echo "another leaf already holds this worktree: $lock_root/lock" >&2
    else
        echo "another leaf is starting in this worktree: $lock_root/lock" >&2
    fi
    show_status >&2
    exit 3
fi

# The lock is held from here on; every later failure must release it.
child=
leaf_pid=
stopping=0

leaf_session_pid() {
    # Prefer the run's pid file (the leaf's own session leader); fall back to
    # the current pointer so a signal before the run dir is ready still works.
    for candidate in "${child_pid_file:-}" "$lock_root/current/leaf.child.pid"; do
        [ -n "$candidate" ] && [ -f "$candidate" ] || continue
        value=$(cat "$candidate" 2>/dev/null || true)
        case "$value" in
            ''|*[!0-9]*) continue ;;
        esac
        printf '%s\n' "$value"
        return 0
    done
    return 0
}

stop_leaf() {
    [ "$stopping" = 1 ] && return 0
    stopping=1
    pid=$(leaf_session_pid)
    case "$pid" in
        ''|*[!0-9]*) pid= ;;
    esac
    if [ -z "$pid" ]; then
        stopping=0
        return 0
    fi
    # The leaf is a session leader: children may sit in their own groups and
    # may ignore TERM. Signal the session, wait, then KILL until no member of
    # that session survives.
    pkill -TERM -s "$pid" 2>/dev/null || true
    kill -TERM "-$pid" 2>/dev/null || true
    kill -TERM "$pid" 2>/dev/null || true
    i=0
    while [ "$i" -lt 50 ] && session_alive "$pid"; do
        sleep 0.1
        i=$((i + 1))
    done
    if session_alive "$pid"; then
        pkill -KILL -s "$pid" 2>/dev/null || true
        kill -KILL "-$pid" 2>/dev/null || true
        kill -KILL "$pid" 2>/dev/null || true
        i=0
        while [ "$i" -lt 50 ] && session_alive "$pid"; do
            sleep 0.1
            i=$((i + 1))
        done
    fi
    stopping=0
}

cleanup() {
    # A fatal signal outside the trapped set still reaches EXIT. Never release
    # the worktree while any member of the leaf session is alive.
    stop_leaf
    sid=$(leaf_session_pid)
    if [ -n "$sid" ] && session_alive "$sid"; then
        echo "leaf session $sid survived teardown; keeping the lock" >&2
        return 0
    fi
    # Only the wrapper that wrote the pid file may clear it; otherwise a late
    # cleanup could wipe a successor's state.
    if [ -f "$lock_root/leaf.pid" ]; then
        recorded=$(cat "$lock_root/leaf.pid" 2>/dev/null || true)
        if [ -n "$recorded" ] && [ "$recorded" != "$$" ]; then
            return 0
        fi
    fi
    rm -rf "$lock_root/lock"
    rm -f "$lock_root/leaf.pid"
}

kill_leaf() {
    code=${1:-130}
    stop_leaf
    {
        echo "finished=$(date -u +%Y-%m-%dT%H:%M:%SZ)"
        echo "exit=$code"
    } >> "${run:-/dev/null}/meta.env" 2>/dev/null || true
    exit "$code"
}

trap cleanup EXIT
trap 'kill_leaf 130' INT
trap 'kill_leaf 143' TERM
trap 'kill_leaf 129' HUP
trap 'kill_leaf 138' USR1
trap 'kill_leaf 140' USR2

mkdir -p "$run" || exit 1
mkdir -p "$lock_root"
ln -sfn "$run" "$lock_root/current" || exit 1

echo $$ > "$lock_root/leaf.pid" || {
    echo "cannot write $lock_root/leaf.pid" >&2
    exit 1
}

started=$(date -u +%Y-%m-%dT%H:%M:%SZ)
{
    echo "lane=$lane"
    echo "worktree=$worktree"
    echo "head=$(git -C "$worktree" rev-parse HEAD 2>/dev/null || echo unknown)"
    echo "prompt=$prompt"
    echo "model=$model"
    echo "started=$started"
} > "$run/meta.env"

approve_args=
if [ "$auto_approve" = 1 ]; then
    approve_args="--auto-approve --trust"
fi

# setsid gives the leaf its own session, so there is no controlling terminal to
# prompt on and a TERM can stop the whole group. stdin is /dev/null as well.
detach=
if command -v setsid >/dev/null 2>&1; then
    detach="setsid -w"
fi
child_pid_file=$run/leaf.child.pid

set +e
# shellcheck disable=SC2086  # approve_args is a fixed two-word flag list
env \
    -u SHELLOPTS \
    SCOURGE_NO_SYSTEMD="${SCOURGE_NO_SYSTEMD:-1}" \
    TMPDIR="${TMPDIR:-/tmp}" \
    GIT_TERMINAL_PROMPT=0 \
    GIT_ASKPASS=/bin/true \
    SSH_ASKPASS=/bin/false \
    SSH_ASKPASS_REQUIRE=force \
    SUDO_ASKPASS=/bin/false \
    DEBIAN_FRONTEND=noninteractive \
    $detach sh -c 'echo $$ > "$1"; shift; exec "$@"' leaf-session "$child_pid_file" "$VIBE_BIN" \
        --prompt-file "$prompt" \
        --workdir "$worktree" \
        --model "$model" \
        --thinking "$thinking" \
        --output "$output" \
        --output-dir "$run" \
        --max-turns "$max_turns" \
        --time-limit "$time_limit" \
        $approve_args \
    < /dev/null > "$run/stream.log" 2>&1 &
child=$!
wait "$child"
rc=$?
set -e

finished=$(date -u +%Y-%m-%dT%H:%M:%SZ)
{
    echo "finished=$finished"
    echo "exit=$rc"
} >> "$run/meta.env"

case "$rc" in
    0) final=0 ;;
    3) final=4 ;;   # Vibe uses 3 for its own time limit
    *) final=$rc ;;
esac

echo "exit=$final"
echo "run=$run"
echo "state=$lock_root"
tail -n 40 "$run/stream.log" 2>/dev/null || true
exit "$final"
