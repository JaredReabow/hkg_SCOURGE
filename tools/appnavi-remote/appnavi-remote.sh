#!/bin/sh
# SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
# SPDX-License-Identifier: AGPL-3.0-only
# TARGET: Ioniq 5 Gen5W_L, firmware NE_E.EUR.S5W_L.001.001.260128
# Send only the two ApplicationManager transitions qualified on 2026-12-17.
set -eu

VERSION=0.1.0
SESSION_FILE=${APPNAVI_REMOTE_SESSION_FILE:-/tmp/session_appmgr}
DBUS_SEND=${APPNAVI_REMOTE_DBUS_SEND:-/usr/bin/dbus-send}
SLEEP=${APPNAVI_REMOTE_SLEEP:-/bin/sleep}
DEST=com.lge.hyundai.avn.appmanager

usage() {
    echo 'usage: appnavi-remote.sh map|home|status|plan|--version' >&2
    exit 2
}

fail() {
    echo "appnavi-remote: $*" >&2
    exit 1
}

session() {
    [ -s "$SESSION_FILE" ] || fail "HMI session file is missing: $SESSION_FILE"
    address=$(
        awk '
            NR == 1 { address = $0 }
            NR > 1 { bad = 1 }
            END {
                if (NR != 1 || bad || address ~ /\r/) exit 1
                print address
            }
        ' "$SESSION_FILE"
    ) || fail 'HMI session file must contain exactly one address line'
    # Format validation does not establish bus freshness or identity.
    printf '%s\n' "$address" | grep -Eq '^unix:(abstract|path)=/tmp/dbus-[A-Za-z0-9]+(,guid=[0-9a-f]+)?$' ||
        fail 'HMI session address has an unexpected format'
    DBUS_SESSION_BUS_ADDRESS=$address
    export DBUS_SESSION_BUS_ADDRESS
    [ -x "$DBUS_SEND" ] || fail "dbus-send is unavailable: $DBUS_SEND"
}

query() {
    member=$1
    result=$(
        "$DBUS_SEND" --session --print-reply --reply-timeout=3000 \
            --dest="$DEST" /Information \
            "com.lge.avn.appmanager.info.$member" int32:1
    ) || fail "ApplicationManager $member query failed"
    value=$(
        printf '%s\n' "$result" | awk '
            $1 == "int32" {
                if (NF != 2 || $2 !~ /^[0-9]+$/) bad = 1
                else if (found) bad = 1
                else {
                    value = $2
                    found = 1
                }
            }
            END {
                if (bad || !found) exit 1
                print value
            }
        '
    ) || fail "ApplicationManager $member returned no valid app ID"
    case "$value" in
        ''|*[!0-9]*) fail "ApplicationManager $member returned no valid app ID" ;;
    esac
    printf '%s\n' "$value"
}

status() {
    manager=$(query ask_appmanager_application)
    drawing=$(query ask_drawing_application)
    printf 'manager=%s drawing=%s\n' "$manager" "$drawing"
}

[ "$#" -eq 1 ] || usage
case "$1" in
    --version) echo "$VERSION"; exit 0 ;;
    plan)
        echo 'map: ApplicationManager request 302,0,309,1,0; expect manager=drawing=30'
        echo 'home: ApplicationManager request 302,0,322,1,0; expect manager=drawing=11'
        exit 0 ;;
    status) session; status; exit 0 ;;
    map) reason=309; expected=30 ;;
    home) reason=322; expected=11 ;;
    *) usage ;;
esac

session
# The call is intentionally sent once. Polling below only observes state.
"$DBUS_SEND" --session --print-reply --reply-timeout=3000 \
    --dest="$DEST" /transition \
    com.lge.avn.appmanager.screentransition.request \
    int32:302 int32:0 "int32:$reason" int32:1 int32:0 >/dev/null ||
    fail "ApplicationManager $1 transition failed"

attempt=0
while [ "$attempt" -lt 5 ]; do
    manager=$(query ask_appmanager_application)
    drawing=$(query ask_drawing_application)
    if [ "$manager" = "$expected" ] && [ "$drawing" = "$expected" ]; then
        printf '%s: manager=%s drawing=%s\n' "$1" "$manager" "$drawing"
        exit 0
    fi
    attempt=$((attempt + 1))
    [ "$attempt" -lt 5 ] || break
    "$SLEEP" 1
done
fail "$1 not verified after five observations (manager=$manager drawing=$drawing; expected=$expected)"
