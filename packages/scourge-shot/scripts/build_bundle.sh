#!/bin/sh
# SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
# SPDX-License-Identifier: AGPL-3.0-only
# TARGET: Ioniq 5 Gen5W_L, firmware NE_E.EUR.S5W_L.001.001.260128 (EU).
#
# Assemble the clean schema-2 bundle for scourge-pkg. The source tree also
# carries host/ tests/ docs/; the manager bundle contains only manifest.json
# and payload/.
#
# Fresh install:  sh scripts/build_bundle.sh
# Upgrade:        sh scripts/build_bundle.sh --prior-sha256 <installed-sha256>
set -eu

HERE=$(CDPATH= cd -- "$(dirname -- "$0")" && pwd)
ROOT=$(CDPATH= cd -- "$HERE/.." && pwd)
OUT="$ROOT/out/bundle/scourge-shot"
PRIOR=

while [ "$#" -gt 0 ]; do
    case "$1" in
        --prior-sha256)
            [ "$#" -ge 2 ] || { echo "--prior-sha256 needs a value" >&2; exit 2; }
            PRIOR=$2
            shift
            ;;
        -h|--help)
            echo "usage: $0 [--prior-sha256 <installed-sha256>]"
            exit 0
            ;;
        *)
            echo "unknown option: $1" >&2
            exit 2
            ;;
    esac
    shift
done

case "$OUT" in
    "$ROOT"/out/bundle/*) ;;
    *) echo "refusing unsafe bundle path: $OUT" >&2; exit 1 ;;
esac

python3 "$HERE/verify_bundle.py" --dir "$ROOT"
rm -rf "$OUT"
mkdir -p "$OUT"
cp -a "$ROOT/manifest.json" "$OUT/manifest.json"
cp -a "$ROOT/payload" "$OUT/payload"
if [ -n "$PRIOR" ]; then
    python3 "$HERE/set_bundle_prior.py" --manifest "$OUT/manifest.json" \
        --sha256 "$PRIOR"
fi
python3 "$HERE/verify_bundle.py" --dir "$OUT"
echo "bundle: $OUT"
