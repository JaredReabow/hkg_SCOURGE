#!/bin/sh
# SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
# SPDX-License-Identifier: AGPL-3.0-only
# Build the experimental AltUI loopback config writer.
# Usage: sh scripts/build_altui_configd.sh [OUT]
set -eu
HERE=$(CDPATH= cd -- "$(dirname "$0")/.." && pwd)
OUT="${1:-$HERE/out/altui-configd}"
mkdir -p "$(dirname "$OUT")"
CC="${CC:-gcc}"
if "$CC" -O2 -static -Wall -Wextra -Werror -s \
        "$HERE/host/altui-configd.c" -o "$OUT" 2>/dev/null; then
    :
else
    "$CC" -O2 -Wall -Wextra -Werror -s \
        "$HERE/host/altui-configd.c" -o "$OUT"
fi
echo "built: $OUT"
