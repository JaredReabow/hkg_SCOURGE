#!/bin/sh
# SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
# SPDX-License-Identifier: AGPL-3.0-only
# aa_shim CarPlay-focus interposers against fake persistence + CarPlay framework libraries (host only, nothing touches /rw_data).
set -eu
cd "$(dirname "$0")/.."
T=$(mktemp -d /tmp/hudnav-cpfocus.XXXXXX)
trap 'rm -rf "$T"' EXIT
export HUDNAV_CP_FOCUS_FILE="$T/cp-focus-enable" HUDNAV_AA_TRACE_FILE="$T/trace.on" HUDNAV_AA_TRACE_LOG="$T/trace.log"
: > "$T/trace.on"
K=APP_PROJECTION_CP_DISCONNECT_IN_FG
run() { LD_PRELOAD=./out/aa_shim.so LD_LIBRARY_PATH=./out "$@"; }
pass=0
ok() { pass=$((pass + 1)); }

# switch off: stock behaviour even in AppProjection
run env HUDNAV_FORCE=1 ./out/cp_focus_probe "$K" 0 0 && ok
# switch on, in AppProjection: "0" is reported as "1", logged once, nothing written
: > "$HUDNAV_CP_FOCUS_FILE"
run env HUDNAV_FORCE=1 ./out/cp_focus_probe "$K" 0 1 && ok
grep -q "CPFOCUS $K read 0 -> reported 1" "$T/trace.log" && ok
# already "1": unchanged
run env HUDNAV_FORCE=1 ./out/cp_focus_probe "$K" 1 1 && ok
# other values / other keys / missing key pass through
run env HUDNAV_FORCE=1 ./out/cp_focus_probe "$K" 00 00 && ok
run env HUDNAV_FORCE=1 ./out/cp_focus_probe "$K" true true && ok
run env HUDNAV_FORCE=1 ./out/cp_focus_probe APP_PROJECTION_OTHER 0 ERR && ok
# not AppProjection (no force): inert even with the switch on
rm -f "$T/trace.log"
run ./out/cp_focus_probe "$K" 0 0 && ok
[ ! -s "$T/trace.log" ] && ok
# sanity: without the shim the switch has no effect
LD_LIBRARY_PATH=./out HUDNAV_FORCE=1 ./out/cp_focus_probe "$K" 0 0 && ok
# session start (mid-drive connect): RequestUI("") only with switch on + disclaimer accepted + AppProjection
export HUDNAV_CP_FOCUS_DELAY_MS=50
: > "$HUDNAV_CP_FOCUS_FILE"; rm -f "$T/trace.log"
run env HUDNAV_FORCE=1 ./out/cp_session_probe 1 1 && ok
grep -q "CPFOCUS RequestUI(\"\") sent after session start" "$T/trace.log" && ok
run env HUDNAV_FORCE=1 ./out/cp_session_probe 0 0 && ok          # disclaimer not accepted yet
rm -f "$HUDNAV_CP_FOCUS_FILE"
run env HUDNAV_FORCE=1 ./out/cp_session_probe 1 0 && ok          # switch off: original only
: > "$HUDNAV_CP_FOCUS_FILE"
run ./out/cp_session_probe 1 0 && ok                             # not AppProjection: inert
LD_LIBRARY_PATH=./out HUDNAV_FORCE=1 ./out/cp_session_probe 1 0 && ok   # sanity: no shim, no request
[ "$pass" -eq 16 ] || { echo "cp focus tests: only $pass/16 passed"; exit 1; }
echo "cp focus tests passed ($pass)"
