#!/bin/sh
# SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
# SPDX-License-Identifier: AGPL-3.0-only
# Protected package: verify instead of restoring.
set -eu
HERE=$(CDPATH= cd -- "$(dirname "$0")" && pwd)
OUT="${SIGFREE_RESULT:-$HERE/run_stuff_result.txt}"
PKG="${SCOURGE_BIN_DIR:-/app/share/scourge/bin}/scourge-pkg"
if [ ! -x "$PKG" ]; then
    printf 'status=FAIL\nerror=scourge-pkg-not-found\n' > "$OUT"
    exit 1
fi
if "$PKG" verify sigfree > "$HERE/sigfree_verify.txt" 2>&1; then
    printf 'status=OK\npackage=sigfree\naction=verify\nnote=protected; no uninstall\n' > "$OUT"
    exit 0
fi
printf 'status=DRIFT\npackage=sigfree\naction=verify\n' > "$OUT"
exit 3
