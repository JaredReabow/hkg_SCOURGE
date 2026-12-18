#!/bin/sh
# SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
# SPDX-License-Identifier: AGPL-3.0-only
# TARGET: AppHomeScreen eco3.0, Gen5W_L EU 260128
# Offline Qt gate for the platform adapter spike. No OEM QML is read, patched
# or staged: the fixture registry and demo package QML are copied into
# throwaway /rw_data and AppHomeScreen/qml_eco3.0 trees, then qmltestrunner
# renders the host offscreen.
#
# SCOURGE_ADAPTER_REGISTRY=<dir> runs the real-registry mode instead: <dir> must
# hold rw_data/scourge/ui/registry.json and app/share/AppHomeScreen/qml_eco3.0,
# as staged by tools/vm/tests/test_adapter_real_registry.py from an install the
# real manager performed. The same adapter QML runs against the published
# registry and the QML it points at (tst_real_registry.qml), and the synthetic
# revision-bump and screenshot cases are skipped.
set -eu

HERE=$(CDPATH= cd -- "$(dirname "$0")/.." && pwd)
OUT="${SCOURGE_ADAPTER_OUT:-/tmp/opencode/adapter-spike}"
RUNNER="${QMLTESTRUNNER:-}"
if [ -z "$RUNNER" ]; then
    RUNNER=$(command -v qmltestrunner || true)
fi
[ -n "$RUNNER" ] || RUNNER=/usr/lib/qt6/bin/qmltestrunner
[ -x "$RUNNER" ] || {
    echo "qmltestrunner (Qt 6) is required" >&2
    exit 1
}

MODE=fixture
REGISTRY_ROOT=
if [ -n "${SCOURGE_ADAPTER_REGISTRY:-}" ]; then
    MODE=registry
    REGISTRY_ROOT=$SCOURGE_ADAPTER_REGISTRY
    [ -f "$REGISTRY_ROOT/rw_data/scourge/ui/registry.json" ] || {
        echo "FAIL: $REGISTRY_ROOT/rw_data/scourge/ui/registry.json is missing" >&2
        exit 1
    }
    [ -d "$REGISTRY_ROOT/app/share/AppHomeScreen/qml_eco3.0" ] || {
        echo "FAIL: $REGISTRY_ROOT/app/share/AppHomeScreen/qml_eco3.0 is missing" >&2
        exit 1
    }
fi

WORK=$(mktemp -d "${TMPDIR:-/tmp}/adapter-spike.XXXXXX")
SERVER_PID=
cleanup() {
    if [ -n "${SERVER_PID:-}" ]; then
        kill "$SERVER_PID" 2>/dev/null || true
    fi
    rm -rf "$WORK"
}
trap cleanup EXIT INT TERM

mkdir -p "$OUT" \
    "$WORK/app/share/AppHomeScreen/qml_eco3.0" \
    "$WORK/rw_data/scourge/ui" \
    "$WORK/stubs"
cp "$HERE/qml/AdapterHome.qml" "$WORK/"
cp "$HERE/qml/AdapterContent.qml" "$WORK/"
cp "$HERE/qml/AdapterPageHost.qml" "$WORK/"
cp "$HERE/qml/AdapterTileDelegate.qml" "$WORK/"
cp "$HERE/qml/AdapterAllMenus.qml" "$WORK/"
cp "$HERE/qml/Registry.qml" "$WORK/"
cp "$HERE/tests/stubs/AppHomeModel.qml" "$HERE/tests/stubs/qmldir" "$WORK/stubs/"
if [ "$MODE" = registry ]; then
    cp -R "$REGISTRY_ROOT/app/share/AppHomeScreen/qml_eco3.0/." \
        "$WORK/app/share/AppHomeScreen/qml_eco3.0/"
    cp "$REGISTRY_ROOT/rw_data/scourge/ui/registry.json" \
        "$WORK/rw_data/scourge/ui/registry.json"
    cp "$HERE/tests/real-registry/tst_real_registry.qml" "$WORK/"
else
    mkdir -p \
        "$WORK/app/share/AppHomeScreen/qml_eco3.0/component/scourge-packages/adapter-demo" \
        "$WORK/app/share/AppHomeScreen/qml_eco3.0/HomeScreen/scourge-packages/adapter-demo" \
        "$WORK/app/share/AppHomeScreen/qml_eco3.0/component/scourge-packages/metadata-demo" \
        "$WORK/app/share/AppHomeScreen/qml_eco3.0/HomeScreen/scourge-packages/metadata-demo" \
        "$WORK/app/share/AppHomeScreen/qml_eco3.0/component/scourge-packages/multi-demo/tiles/clock" \
        "$WORK/app/share/AppHomeScreen/qml_eco3.0/HomeScreen/scourge-packages/multi-demo/pages/clock" \
        "$WORK/metadata"
    cp "$HERE/qml/demo/DemoTile.qml" \
       "$WORK/app/share/AppHomeScreen/qml_eco3.0/component/scourge-packages/adapter-demo/Tile.qml"
    cp "$HERE/qml/demo/DemoPage.qml" \
       "$WORK/app/share/AppHomeScreen/qml_eco3.0/HomeScreen/scourge-packages/adapter-demo/Page.qml"
    cp "$HERE/qml/demo/DemoTile.qml" \
       "$WORK/app/share/AppHomeScreen/qml_eco3.0/component/scourge-packages/multi-demo/tiles/clock/Tile.qml"
    cp "$HERE/qml/demo/DemoPage.qml" \
       "$WORK/app/share/AppHomeScreen/qml_eco3.0/HomeScreen/scourge-packages/multi-demo/pages/clock/Page.qml"
    cp "$HERE/tests/fixtures/metadata/Tile.qml" \
       "$WORK/app/share/AppHomeScreen/qml_eco3.0/component/scourge-packages/metadata-demo/Tile.qml"
    cp "$HERE/qml/demo/DemoPage.qml" \
       "$WORK/app/share/AppHomeScreen/qml_eco3.0/HomeScreen/scourge-packages/metadata-demo/Page.qml"
    cp "$HERE/tests/fixtures/rw_data/scourge/ui/registry.json" \
       "$WORK/rw_data/scourge/ui/registry.json"
    cp "$HERE/tests/fixtures/metadata/registry.json" \
       "$WORK/metadata/registry.json"
    cp "$HERE/tests/tst_adapter.qml" "$WORK/"
    cp "$HERE/tests/tst_metadata.qml" "$WORK/"
fi

PORT=
if [ "$MODE" = fixture ]; then
    python3 "$HERE/tests/revision_server.py" \
        --root "$WORK/rw_data/scourge/ui" \
        --qml-root "$WORK/app/share/AppHomeScreen/qml_eco3.0" \
        --port-file "$WORK/server.port" >"$OUT/revision-server.log" 2>&1 &
    SERVER_PID=$!
    for _ in $(seq 1 100); do
        [ -s "$WORK/server.port" ] && break
        sleep 0.1
    done
    [ -s "$WORK/server.port" ] || {
        echo "FAIL: revision helper did not start" >&2
        cat "$OUT/revision-server.log" >&2 || true
        exit 1
    }
    PORT=$(cat "$WORK/server.port")
fi

BumpUrl=
[ -z "$PORT" ] || BumpUrl="http://127.0.0.1:$PORT/bump"
cat > "$WORK/TestEnv.qml" <<EOF
import QtQuick 2.0
QtObject {
    property string registryUrl: "file://$WORK/rw_data/scourge/ui/registry.json"
    property string qmlRoot: "file://$WORK/app/share/AppHomeScreen/qml_eco3.0/"
    property string bumpUrl: "$BumpUrl"
    property string metadataRegistryUrl: "file://$WORK/metadata/registry.json"
    property string outDir: "$OUT"
}
EOF

python3 "$HERE/tests/check_contracts.py" "$HERE/qml"

echo "== qmltestrunner ($RUNNER), offscreen software backend =="
set +e
(
    cd "$WORK" && \
    QT_QPA_PLATFORM=offscreen \
    QT_QUICK_BACKEND=software \
    QSG_RHI_BACKEND=software \
    QML_XHR_ALLOW_FILE_READ=1 \
    "$RUNNER" -input "$WORK" -o -,txt >"$OUT/runner.txt" 2>&1
)
STATUS=$?
set -e
cat "$OUT/runner.txt"
[ "$STATUS" -eq 0 ] || {
    echo "FAIL: qmltestrunner exited $STATUS" >&2
    exit "$STATUS"
}
grep -q 'Totals:.*0 failed' "$OUT/runner.txt" || {
    echo "FAIL: qmltestrunner reported failures" >&2
    exit 1
}
if grep -q 'non-conforming QML path' "$OUT/runner.txt"; then
    echo "FAIL: the adapter rejected a published registry path" >&2
    exit 1
fi

if [ "$MODE" = fixture ]; then
    python3 "$HERE/tests/check_screenshots.py" "$OUT"
fi
{
    echo "runner=$RUNNER"
    echo "mode=$MODE"
    echo "commit=$(git -C "$HERE/../.." rev-parse HEAD 2>/dev/null || echo unknown)"
    echo "dirty=$(git -C "$HERE/../.." status --porcelain 2>/dev/null | tr '\n' ';')"
    echo "firmware=NE_E.EUR.S5W_L.001.001.260128"
    echo "panel=1920x720 and 1280x720 (offscreen)"
    echo "registry_root=$WORK/rw_data/scourge/ui (throwaway)"
    echo "QT_QPA_PLATFORM=offscreen"
    echo "QT_QUICK_BACKEND=software"
    echo "QSG_RHI_BACKEND=software"
    echo "adapter_qml_sha256:"
    sha256sum "$HERE/qml/"*.qml "$HERE/qml/demo/"*.qml
    if [ "$MODE" = registry ]; then
        echo "staged_registry=$REGISTRY_ROOT/rw_data/scourge/ui/registry.json"
        echo "staged_registry_sha256:"
        sha256sum "$REGISTRY_ROOT/rw_data/scourge/ui/registry.json"
    else
        echo "fixture_sha256:"
        sha256sum "$HERE/tests/fixtures/rw_data/scourge/ui/registry.json"
    fi
} >"$OUT/environment.txt"
if [ "$MODE" = registry ]; then
    echo "PASS: adapter Qt gate on the manager-generated registry; screenshots in $OUT"
else
    echo "PASS: adapter spike Qt gate; screenshots in $OUT"
fi
