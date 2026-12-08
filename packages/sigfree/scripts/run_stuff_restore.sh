#!/bin/sh
# SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
# SPDX-License-Identifier: AGPL-3.0-only
# Restore is intentionally unsupported for sigfree. Verify and report.
set -eu
USB_DIR="${USB_DIR:-$(CDPATH= cd -- "$(dirname "$0")" && pwd)}"
OUT="$USB_DIR/run_stuff_result.txt"
PKG="${SCOURGE_PKG_BIN:-/app/share/scourge/bin/scourge-pkg}"
if [ ! -x "$PKG" ]; then
    printf 'status=FAIL\nerror=scourge-pkg-not-found\n' > "$OUT"
    exit 1
fi
SCOURGE_ROOT="${SCOURGE_ROOT:-/rw_data/scourge}"
export SCOURGE_ROOT
if "$PKG" verify sigfree > "$USB_DIR/sigfree_verify.txt" 2>&1; then
    printf 'status=OK\npackage=sigfree\naction=verify\nnote=protected; no uninstall\n' > "$OUT"
    exit 0
fi
printf 'status=DRIFT\npackage=sigfree\naction=verify\n' > "$OUT"
exit 3
