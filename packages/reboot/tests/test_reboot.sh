#!/bin/sh
# SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
# SPDX-License-Identifier: AGPL-3.0-only
set -eu
HERE=$(cd "$(dirname "$0")" && pwd)
ROOT=$(dirname "$HERE")
make -C "$ROOT/src"
python3 "$HERE/test_qml.py"
python3 "$HERE/test_reboot.py"
python3 "$HERE/../scripts/build_manifest.py"
