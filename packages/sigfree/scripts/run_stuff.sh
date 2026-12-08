#!/bin/sh
# SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
# SPDX-License-Identifier: AGPL-3.0-only
# Root run_stuff.sh wrapper for a sigfree-only stick.
# This is an owner root script, not a general package installer.
set -eu
USB_DIR="${USB_DIR:-$(CDPATH= cd -- "$(dirname "$0")" && pwd)}"
OUT="$USB_DIR/run_stuff_result.txt"
PKG="${SCOURGE_PKG_BIN:-}"
if [ -z "$PKG" ]; then
    for candidate in /app/share/scourge/bin/scourge-pkg /rw_data/scourge/bin/scourge-pkg "$USB_DIR/payload/bin/scourge-pkg"; do
        [ -x "$candidate" ] && { PKG=$candidate; break; }
    done
fi
if [ -z "$PKG" ] || [ ! -x "$PKG" ]; then
    printf 'status=FAIL\nerror=scourge-pkg-not-found\n' > "$OUT"
    exit 1
fi
SCOURGE_ROOT="${SCOURGE_ROOT:-/rw_data/scourge}"
SCOURGE_FS_ROOT="${SCOURGE_FS_ROOT:-/}"
export SCOURGE_ROOT SCOURGE_FS_ROOT
if "$PKG" apply-builtin sigfree --approve > "$USB_DIR/sigfree_result.json" 2>&1; then
    status=OK
else
    status=FAIL
fi
{
    printf 'status=%s\n' "$status"
    printf 'package=sigfree\n'
    printf 'result=%s/sigfree_result.json\n' "$USB_DIR"
} > "$OUT"
[ "$status" = OK ] || exit 1
