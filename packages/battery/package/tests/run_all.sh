#!/bin/sh
# SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
# SPDX-License-Identifier: AGPL-3.0-only
# Offline package gate: manifest shape, signed bundle, adapter QML.
set -eu
HERE=$(CDPATH= cd -- "$(dirname "$0")" && pwd)
REPO=$(CDPATH= cd -- "$HERE/../../../.." && pwd)
python3 "$HERE/test_manifest.py" -v
python3 "$HERE/test_bundle.py" -v
python3 "$HERE/test_adapter_qt.py"
python3 "$HERE/test_apply_fixture.py"
python3 "$HERE/test_adopt_fixture.py"
python3 "$HERE/test_legacy_assets.py" -v
python3 "$HERE/test_legacy_catalog.py" -v
python3 "$HERE/test_legacy_payload.py" -v
# Release/transport lane. It needs a built scourge-pkg for the plan assertion,
# so it stays out of the package gate when the manager is not built; the
# release tools themselves are tested by tools/battery/tests/test_release.py.
PKG_BIN=${SCOURGE_PKG_BIN:-$REPO/packages/manager/out/bin/scourge-pkg}
if [ -x "$PKG_BIN" ]; then
    python3 "$REPO/tools/battery/tests/test_release.py"
else
    echo "SKIP: release/transport tests need scourge-pkg ($PKG_BIN)"
    echo "SKIP: build it with: sh packages/manager/scripts/build.sh"
fi
echo "PASS: Battery package offline tests"
