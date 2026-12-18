#!/bin/sh
# SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
# SPDX-License-Identifier: AGPL-3.0-only
# TARGET: Ioniq 5 Gen5W_L, firmware NE_E.EUR.S5W_L.001.001.260128 (EU).
#
# First-party UI-ready gate for debloat-ui-gate (WIP, VM-only). Waits a bounded
# time for the early-background splash process to appear, then waits for that
# process to exit (Home's first frame), capped by a failsafe so gated units
# still start when the splash/launcher is absent or stuck. Logs only under
# /log_data, capped in place at 32 KiB.
set -u

PIDOF=${UI_GATE_PIDOF:-/bin/pidof}
SLEEP=${UI_GATE_SLEEP:-/bin/sleep}
APPEAR_MAX=${UI_GATE_APPEAR_TICKS:-8}
EXIT_MAX=${UI_GATE_EXIT_TICKS:-24}
POLL=${UI_GATE_POLL:-0.25}
LOG=${UI_GATE_LOG:-/log_data/debloat-ui-gate.log}
LOGDIR=${LOG%/*}

log() {
    ts=$(date -u '+%Y-%m-%dT%H:%M:%SZ' 2>/dev/null) || ts=unknown
    if [ "$LOGDIR" = "$LOG" ] || [ ! -d "$LOGDIR" ]; then
        return 0
    fi
    if [ -f "$LOG" ]; then
        sz=$(wc -c < "$LOG" 2>/dev/null | tr -d ' \n')
        case "$sz" in
            ''|*[!0-9]*) ;;
            *)
                if [ "$sz" -gt 32768 ]; then
                    tmp="$LOG.tmp.$$"
                    if tail -c 16384 "$LOG" > "$tmp" 2>/dev/null; then
                        mv -f "$tmp" "$LOG" 2>/dev/null ||
                            rm -f "$tmp" 2>/dev/null || true
                    else
                        rm -f "$tmp" 2>/dev/null || true
                    fi
                fi
                ;;
        esac
    fi
    printf '%s %s\n' "$ts" "$*" >> "$LOG" 2>/dev/null || true
}

case "$APPEAR_MAX:$EXIT_MAX" in
    *[!0-9:]*|:*|*:|*::*)
        log "invalid tick limit; releasing gate"
        exit 0
        ;;
esac

ROOT_PREFIX=${UI_GATE_ROOT:-}
case "$ROOT_PREFIX" in
    /|"") ROOT_PREFIX= ;;
    */) ROOT_PREFIX=${ROOT_PREFIX%/} ;;
esac
STATE_FILE=${UI_GATE_STATE:-$ROOT_PREFIX/rw_data/tweaks/debloat/ui-gate/state}
if [ -f "$STATE_FILE" ] && grep -qx 'off' "$STATE_FILE" 2>/dev/null; then
    log "debloat toggle off; releasing gate immediately"
    exit 0
fi

early=""
ticks=0
while [ "$ticks" -lt "$APPEAR_MAX" ]; do
    pids=$("$PIDOF" early-background 2>/dev/null || true)
    if [ -n "$pids" ]; then
        # pidof may print several PIDs; first word is enough to watch.
        set -- $pids
        early=${1:-}
        [ -n "$early" ] && break
    fi
    "$SLEEP" "$POLL" 2>/dev/null || true
    ticks=$((ticks + 1))
done

if [ -z "$early" ]; then
    log "no early-background within $APPEAR_MAX ticks; releasing gate"
    exit 0
fi

log "early-background pid=$early; waiting for Home frame"
ticks=0
while [ "$ticks" -lt "$EXIT_MAX" ]; do
    kill -0 "$early" 2>/dev/null || break
    "$SLEEP" "$POLL" 2>/dev/null || true
    ticks=$((ticks + 1))
done

if kill -0 "$early" 2>/dev/null; then
    log "failsafe after $EXIT_MAX ticks with early-background still present; releasing gate"
else
    log "early-background exited after $ticks ticks; releasing gate"
fi
exit 0
