#!/bin/sh
# SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
# SPDX-License-Identifier: AGPL-3.0-only
# Stage the schema-2 power-telemetry payload.
set -eu
HERE=$(CDPATH= cd -- "$(dirname -- "$0")" && pwd)
ROOT=$(CDPATH= cd -- "$HERE/.." && pwd)
OUT=${1:-"$ROOT/out/usb"}
make -C "$ROOT/src"
rm -rf "$OUT"
mkdir -p "$OUT/payload/bin" "$OUT/payload/systemd"
cp "$ROOT/src/power-telemetryd" "$OUT/payload/bin/power-telemetryd"
cp "$ROOT/artifacts/systemd/power-telemetryd.service" "$OUT/payload/systemd/power-telemetryd.service"
chmod 755 "$OUT/payload/bin/power-telemetryd"
chmod 644 "$OUT/payload/systemd/power-telemetryd.service"
echo "staged power-telemetry payload under $OUT"
