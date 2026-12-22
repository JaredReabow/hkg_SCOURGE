#!/bin/sh
# SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
# SPDX-License-Identifier: AGPL-3.0-only
set -eu
HERE=$(CDPATH= cd -- "$(dirname "$0")" && pwd)
ROOT=$(dirname "$HERE")
sh "$ROOT/scripts/build_payload.sh" >/dev/null
python3 "$ROOT/scripts/build_manifest.py"
python3 "$HERE/test_contract.py"
sh "$HERE/test_qml.sh"
echo "PASS: connect-ui package contract, manifest and QML tests"
