#!/bin/sh
# SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
# SPDX-License-Identifier: AGPL-3.0-only
# TARGET: Ioniq 5 Gen5W_L, 260128
# TS1 scaffold: build the shared Tweaks backend payload. The managed schema-2
# manifest and installer are added by the package-platform lane; this script
# deliberately does not install or activate anything.
set -eu
HERE=$(cd "$(dirname "$0")" && pwd)
ROOT=$(dirname "$HERE")
OUT=${1:-"$ROOT/out/usb"}

cd "$ROOT"
echo "== build tweaks-core =="
make -C src

if [ "${SKIP_PERSIST:-0}" = "1" ]; then
    echo "skipping tweaks_persist (SKIP_PERSIST=1)"
else
    sh scripts/build_target_helper.sh || {
        echo "tweaks_persist build failed; rerun with SKIP_PERSIST=1 for a host-only build" >&2
        exit 1
    }
fi

rm -rf "$OUT"
mkdir -p "$OUT/payload/bin" "$OUT/payload/systemd" "$OUT/payload/lib"
cp src/tweaks_core "$OUT/payload/bin/tweaks-core"
cp src/wrandr_wrapper "$OUT/payload/bin/wrandr"
[ -f src/tweaks_persist ] && cp src/tweaks_persist "$OUT/payload/bin/tweaks_persist"
cp artifacts/systemd/tweaks-core.service "$OUT/payload/systemd/"
cp "$ROOT/../common/install_io.sh" "$OUT/payload/lib/" 2>/dev/null || true
[ -f "$ROOT/lib/debloat-lib.sh" ] && install -m 644 "$ROOT/lib/debloat-lib.sh" "$OUT/payload/lib/debloat-lib.sh"
chmod 755 "$OUT/payload/bin/tweaks-core" "$OUT/payload/bin/wrandr"
[ -f "$OUT/payload/bin/tweaks_persist" ] && chmod 755 "$OUT/payload/bin/tweaks_persist"
( cd "$OUT" && find payload -type f -print0 | sort -z | xargs -0 md5sum > manifest.md5 )
echo "payload: $OUT (installer/manifest pending TS1 integration)"
