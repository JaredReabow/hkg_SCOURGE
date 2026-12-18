#!/bin/sh
# SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
# SPDX-License-Identifier: AGPL-3.0-only
# Stage the schema-2 abrp payload.
set -eu
HERE=$(CDPATH= cd -- "$(dirname -- "$0")" && pwd)
ROOT=$(CDPATH= cd -- "$HERE/.." && pwd)
OUT=${1:-"$ROOT/out/usb"}
sh "$ROOT/scripts/build_rust.sh"
rm -rf "$OUT"
mkdir -p "$OUT/payload/bin" "$OUT/payload/systemd"
cp "$ROOT/build/abrp-forwarder" "$OUT/payload/bin/abrp-forwarder"
cp "$ROOT/artifacts/systemd/abrp-forwarder.service" "$OUT/payload/systemd/abrp-forwarder.service"
cp "$ROOT/artifacts/config.example.json" "$OUT/payload/config.example.json"
chmod 755 "$OUT/payload/bin/abrp-forwarder"
chmod 644 "$OUT/payload/systemd/abrp-forwarder.service" "$OUT/payload/config.example.json"
echo "staged abrp payload under $OUT"
