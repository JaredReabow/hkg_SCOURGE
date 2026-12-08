#!/bin/sh
# SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
# SPDX-License-Identifier: AGPL-3.0-only
# Build the sigfree descriptor bundle. It contains no OEM bytes: the manager
# applies its hash-gated built-in operations from config/update_gates.json.
#
# Usage: sh packages/sigfree/scripts/build_payload.sh [OUT_DIR]
#   SCOURGE_SIGNING_KEY=<32-byte hex seed>  optional Ed25519 signature
#   SCOURGE_KEY_ID=<id>                    required with the key
set -eu
HERE=$(CDPATH= cd -- "$(dirname "$0")/.." && pwd)
ROOT=$(CDPATH= cd -- "$HERE/../.." && pwd)
OUT="${1:-$HERE/out/sigfree.scpkg}"
MANAGER="${SCOURGE_PKG_BIN:-$ROOT/packages/manager/out/bin/scourge-pkg}"

rm -rf "$OUT"
mkdir -p "$OUT"
cp -f "$HERE/manifest.json" "$OUT/manifest.json"

if [ -n "${SCOURGE_SIGNING_KEY:-}" ]; then
    [ -n "${SCOURGE_KEY_ID:-}" ] || {
        echo "ERROR: SCOURGE_KEY_ID is required with SCOURGE_SIGNING_KEY" >&2
        exit 1
    }
    [ -x "$MANAGER" ] || {
        echo "ERROR: build the manager first: sh packages/manager/scripts/build.sh" >&2
        exit 1
    }
    "$MANAGER" sign "$OUT" --key-id "$SCOURGE_KEY_ID" --seed-hex "$SCOURGE_SIGNING_KEY"
else
    echo "note: unsigned local bundle (apply with --allow-unsigned or a test key)"
fi

cat > "$OUT/README.txt" <<'EOF'
SCOURGE platform package: Signatureless Updates + DeSMACK
========================================================
Protected package. It installs the eleven updater/launcher stubs and the
persistent DeSMACK flag on firmware NE_E.EUR.S5W_L.001.001.260128.

It ships no OEM binaries. The on-unit manager applies its own hash-gated
operations from config/update_gates.json. A firmware update reverts /app and
can revert /etc; re-run verify after any update.

Uninstall is not supported: the boot guard re-applies the updater stubs.
Use a fresh image (TOCTOU V0.7 or later) to restore a different platform
state. The manual break-glass deployers remain under tools/update-debug/.

Security model: this disables firmware-update signature acceptance and
relaxes SMACK label-write restrictions. It does not change .scpkg package
signature verification.
EOF

(
    cd "$OUT"
    find . -type f ! -name manifest.sig -print | LC_ALL=C sort | while IFS= read -r f; do
        sha256sum "$f"
    done > SHA256SUMS
)
echo "sigfree bundle: $OUT"
cat "$OUT/SHA256SUMS"
