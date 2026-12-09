#!/bin/sh
# SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
# SPDX-License-Identifier: AGPL-3.0-only
# Offline package gate: manifest shape, signed bundle, adapter QML.
set -eu
HERE=$(CDPATH= cd -- "$(dirname "$0")" && pwd)
python3 "$HERE/test_manifest.py" -v
python3 "$HERE/test_bundle.py" -v
python3 "$HERE/test_adapter_qt.py"
python3 "$HERE/test_apply_fixture.py"
python3 "$HERE/test_adopt_fixture.py"
python3 "$HERE/test_legacy_assets.py" -v
python3 "$HERE/test_legacy_catalog.py" -v
python3 "$HERE/test_legacy_payload.py" -v
echo "PASS: Battery package offline tests"
