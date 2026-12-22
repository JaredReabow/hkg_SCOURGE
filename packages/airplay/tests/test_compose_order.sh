#!/bin/sh
# SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
# SPDX-License-Identifier: AGPL-3.0-only
# Guard the composer order: AirPlay patches the Advanced QML, so it must run
# after Wifi1b. Quarantined migrate must not be advertised or accepted.
set -eu
ROOT=$(cd "$(dirname "$0")/../.." && pwd)
LINE=$(sed -n 's/^AVAILABLE="\(.*\)"/\1/p' "$ROOT/compose.sh")
[ -n "$LINE" ] || { echo "AVAILABLE not found" >&2; exit 1; }
position() {
    index=0
    for name in $LINE; do
        index=$((index + 1))
        [ "$name" = "$1" ] && { echo "$index"; return 0; }
    done
    return 1
}
ap=$(position airplay) || { echo "airplay missing from AVAILABLE" >&2; exit 1; }
pos=$(position wifi1b) || { echo "wifi1b missing from AVAILABLE" >&2; exit 1; }
[ "$pos" -lt "$ap" ] || {
    echo "airplay must come after wifi1b (positions $pos vs $ap)" >&2
    exit 1
}
case " $LINE " in
    *" migrate "*) echo "migrate must not be advertised in AVAILABLE" >&2; exit 1 ;;
esac
grep -q 'battery|wifi|tweaks|airplay|wifi1b|java)' "$ROOT/compose.sh" || {
    echo "compose build/stage case does not recognise airplay" >&2
    exit 1
}
WORK=$(mktemp -d "${TMPDIR:-/tmp}/compose-order-refuse.XXXXXX")
trap 'rm -rf "$WORK"' EXIT
TARGET="$WORK/target"
mkdir "$TARGET"
if SCOURGE_SKIP_BUILD=1 sh "$ROOT/compose.sh" "$TARGET" migrate >/dev/null 2>"$WORK/err"; then
    echo "compose must refuse migrate selection" >&2
    exit 1
fi
grep -q 'QUARANTINED' "$WORK/err" || { echo "migrate refusal message missing" >&2; exit 1; }
[ -z "$(ls -A "$TARGET")" ] || { echo "compose wrote target files on migrate refusal" >&2; exit 1; }
echo "airplay compose order: PASS"
