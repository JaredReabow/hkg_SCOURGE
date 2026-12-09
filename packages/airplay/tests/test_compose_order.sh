#!/bin/sh
# SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
# SPDX-License-Identifier: AGPL-3.0-only
# Guard the composer order: AirPlay patches the Advanced QML, so it must run
# after Wifi1b and the migrate stage that rebuild canonical QML.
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
for earlier in wifi1b migrate; do
    pos=$(position "$earlier") || { echo "$earlier missing" >&2; exit 1; }
    [ "$pos" -lt "$ap" ] || {
        echo "airplay must come after $earlier (positions $pos vs $ap)" >&2
        exit 1
    }
done
grep -q 'battery|wifi|tweaks|airplay|wifi1b|migrate|java)\|battery|wifi|tweaks|wifi1b|migrate|airplay|java)' "$ROOT/compose.sh" || {
    echo "compose build/stage case does not recognise airplay" >&2
    exit 1
}
echo "airplay compose order: PASS"
