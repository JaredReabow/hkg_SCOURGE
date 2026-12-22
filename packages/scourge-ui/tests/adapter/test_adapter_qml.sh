#!/bin/sh
# SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
# SPDX-License-Identifier: AGPL-3.0-only
# TARGET: AppHomeScreen eco3.0, Gen5W_L EU 260128
# Production adapter Qt gate. The real component/scourge-adapter QML runs
# against a fixture registry.json + layout.json and package-shaped tile/page
# QML. No OEM QML is read, patched or staged; the fixture tree is throwaway.
#
# SCOURGE_ADAPTER_REGISTRY=<dir> runs the real-registry mode instead: <dir> must
# hold rw_data/scourge/ui/registry.json + layout.json and
# app/share/AppHomeScreen/qml_eco3.0, as staged by
# tools/vm/tests/test_adapter_real_registry.py from an install the real manager
# performed. tst_real_registry.qml then asserts the pair joins, the installed
# tiles verify their qmlGeneration and both pages open.
#
# This is Qt 6 offscreen evidence only. Vendor Qt 5.4 and the external
# stock-init VM are not exercised here; the car remains pending.
set -eu

HERE=$(CDPATH= cd -- "$(dirname "$0")/../.." && pwd)
ADAPTER="$HERE/artifacts/qml/AppHomeScreen/qml_eco3.0/component/scourge-adapter"
OUT="${SCOURGE_ADAPTER_OUT:-/tmp/opencode/production-adapter}"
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
    for required in \
        "$REGISTRY_ROOT/rw_data/scourge/ui/registry.json" \
        "$REGISTRY_ROOT/rw_data/scourge/ui/layout.json"; do
        [ -f "$required" ] || {
            echo "FAIL: $required is missing" >&2
            exit 1
        }
    done
    [ -d "$REGISTRY_ROOT/app/share/AppHomeScreen/qml_eco3.0" ] || {
        echo "FAIL: $REGISTRY_ROOT/app/share/AppHomeScreen/qml_eco3.0 is missing" >&2
        exit 1
    }
fi

WORK=$(mktemp -d "${TMPDIR:-/tmp}/scourge-adapter.XXXXXX")
cleanup() { rm -rf "$WORK"; }
trap cleanup EXIT INT TERM

mkdir -p "$OUT" \
    "$WORK/component" \
    "$WORK/stubs" \
    "$WORK/fixtures" \
    "$WORK/rw_data/scourge/ui" \
    "$WORK/app/share/AppHomeScreen/qml_eco3.0"

cp -R "$ADAPTER" "$WORK/component/scourge-adapter"
cp "$HERE/tests/adapter/AdapterTestHome.qml" "$WORK/"
cp "$HERE/tests/adapter/stubs/AppHomeModel.qml" \
   "$HERE/tests/adapter/stubs/qmldir" "$WORK/stubs/"

if [ "$MODE" = registry ]; then
    cp -R "$REGISTRY_ROOT/app/share/AppHomeScreen/qml_eco3.0/." \
        "$WORK/app/share/AppHomeScreen/qml_eco3.0/"
    cp "$REGISTRY_ROOT/rw_data/scourge/ui/registry.json" \
       "$REGISTRY_ROOT/rw_data/scourge/ui/layout.json" \
        "$WORK/rw_data/scourge/ui/"
    cp "$HERE/tests/adapter/tst_real_registry.qml" "$WORK/"
    REVISION=$(python3 - "$WORK/rw_data/scourge/ui/registry.json" <<'PY'
import json
import sys
from pathlib import Path
print(json.loads(Path(sys.argv[1]).read_text())["revision"])
PY
)
    cat > "$WORK/TestEnv.qml" <<EOF
import QtQuick 2.0
QtObject {
    property string registryUrl: "file://$WORK/rw_data/scourge/ui/registry.json"
    property string layoutUrl: "file://$WORK/rw_data/scourge/ui/layout.json"
    property string fixtures: ""
    property string qmlRoot: "file://$WORK/app/share/AppHomeScreen/qml_eco3.0/"
    property string outDir: "$OUT"
    property int expectedRevision: $REVISION
}
EOF
else
    cp "$HERE/tests/adapter/tst_adapter.qml" "$WORK/"
    cp "$HERE/tests/adapter/fixtures/"*.json "$WORK/fixtures/"
    mkdir -p \
        "$WORK/app/share/AppHomeScreen/qml_eco3.0/component/scourge-packages" \
        "$WORK/app/share/AppHomeScreen/qml_eco3.0/HomeScreen/scourge-packages"

    install_package() {
        pkg=$1
        tile_src=$2
        page_src=$3
        mkdir -p "$WORK/app/share/AppHomeScreen/qml_eco3.0/component/scourge-packages/$pkg" \
                 "$WORK/app/share/AppHomeScreen/qml_eco3.0/HomeScreen/scourge-packages/$pkg"
        cp "$HERE/tests/adapter/fixtures/$tile_src" \
           "$WORK/app/share/AppHomeScreen/qml_eco3.0/component/scourge-packages/$pkg/Tile.qml"
        cp "$HERE/tests/adapter/fixtures/$page_src" \
           "$WORK/app/share/AppHomeScreen/qml_eco3.0/HomeScreen/scourge-packages/$pkg/Page.qml"
    }

    install_package alpha TileV1.qml PageV1.qml
    install_package beta TileV1.qml PageV1.qml
    install_package beta2 TileV2.qml PageV1.qml
    install_package delta TileV1.qml PageV1.qml
    install_package nosignal TileNoSignal.qml PageV1.qml
    install_package contract TileV1.qml PageContract.qml
    install_package contractgen TileV2.qml PageContractGen.qml
    install_package meta TileAuthored.qml PageV1.qml
    install_package metaempty TileAuthored.qml PageV1.qml
    install_package metaoverride TileAuthored.qml PageV1.qml
    mkdir -p "$WORK/app/share/AppHomeScreen/qml_eco3.0/component/scourge-packages/gamma/tiles/g" \
             "$WORK/app/share/AppHomeScreen/qml_eco3.0/HomeScreen/scourge-packages/gamma/pages/g"
    cp "$HERE/tests/adapter/fixtures/TileV1.qml" \
       "$WORK/app/share/AppHomeScreen/qml_eco3.0/component/scourge-packages/gamma/tiles/g/Tile.qml"
    cp "$HERE/tests/adapter/fixtures/PageV1.qml" \
       "$WORK/app/share/AppHomeScreen/qml_eco3.0/HomeScreen/scourge-packages/gamma/pages/g/Page.qml"

    cat > "$WORK/TestEnv.qml" <<EOF
import QtQuick 2.0
QtObject {
    property string registryUrl: "file://$WORK/fixtures/registry.json"
    property string layoutUrl: "file://$WORK/fixtures/layout.json"
    property string fixtures: "file://$WORK/fixtures"
    property string qmlRoot: "file://$WORK/app/share/AppHomeScreen/qml_eco3.0/"
    property string outDir: "$OUT"
    property int expectedRevision: 0
}
EOF
fi

python3 "$HERE/tests/adapter/check_contracts.py" "$ADAPTER"

QML_LINT=$(command -v qmllint || true)
[ -n "$QML_LINT" ] || QML_LINT=/usr/lib/qt6/bin/qmllint
if [ -x "$QML_LINT" ]; then
    for qml in "$ADAPTER"/*.qml; do
        if ! "$QML_LINT" --bare --import disable "$qml" >"$OUT/lint.txt" 2>&1; then
            cat "$OUT/lint.txt" >&2
            echo "FAIL: qmllint rejected $qml" >&2
            exit 1
        fi
    done
fi

if [ "$MODE" = fixture ]; then
    python3 - "$WORK/fixtures" <<'PY'
import json
import sys
from pathlib import Path
root = Path(sys.argv[1])
for name in ("registry.json", "layout.json"):
    doc = json.loads((root / name).read_text())
    assert doc["schema"] == 1, name
    assert doc["revision"] >= 1, name
for name in ("registry-gen2.json", "layout-gen2.json"):
    doc = json.loads((root / name).read_text())
    assert doc["schema"] == 1 and doc["revision"] == 8, name
layout = json.loads((root / "layout.json").read_text())
assert [(t["page"], t["cell"]) for t in layout["tiles"]] == [(1, 0), (1, 7), (2, 3), (3, 11)]
print("PASS: adapter fixtures are schema 1 with explicit page/cell placement")
PY
else
    python3 - "$WORK/rw_data/scourge/ui/registry.json" \
             "$WORK/rw_data/scourge/ui/layout.json" <<'PY'
import json
import sys
from pathlib import Path
registry = json.loads(Path(sys.argv[1]).read_text())
layout = json.loads(Path(sys.argv[2]).read_text())
assert registry["schema"] == 1 and layout["schema"] == 1
assert registry["revision"] == layout["revision"], (registry["revision"], layout["revision"])
keys = {(m["id"], m.get("tile_id", "")) for m in registry["manifests"]}
for tile in layout["tiles"]:
    assert (tile["package"], tile["tile_id"]) in keys, tile
assert layout["tiles"], "the manager placed no tiles"
print(f"PASS: real manager pair revision={registry['revision']} "
      f"tiles={[(t['package'], t['page'], t['cell']) for t in layout['tiles']]}")
PY
fi

echo "== qmltestrunner ($RUNNER), production adapter, $MODE, offscreen software =="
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

if [ "$MODE" = fixture ]; then
    NAMES="home-wide page-wide-v1 page-generation-pending driving-blocked
           driving-confirm layout-missing allapps-blocked page-narrow-v1
           page-contract home-wide-final layout-pages2"
else
    NAMES="home-real page-tweaks page-battery page-reboot"
fi
python3 - "$OUT" "$NAMES" <<'PY'
import sys
from pathlib import Path
from PIL import Image

out = Path(sys.argv[1])
names = sys.argv[2].split()
for name in names:
    path = out / (name + ".png")
    assert path.is_file(), f"missing screenshot {path}"
    image = Image.open(path).convert("RGB")
    colors = image.getcolors(1 << 24) or []
    unique = len(colors)
    assert unique > 40, (name, unique)
    print(f"PASS: {name} {image.size} unique_colors={unique}")
PY

{
    echo "runner=$RUNNER"
    echo "mode=$MODE"
    echo "commit=$(git -C "$HERE/../.." rev-parse HEAD 2>/dev/null || echo unknown)"
    echo "dirty=$(git -C "$HERE/../.." status --porcelain 2>/dev/null | tr '\n' ';')"
    echo "firmware=NE_E.EUR.S5W_L.001.001.260128"
    echo "panel=1920x720 and 1280x720 (offscreen)"
    echo "QT_QPA_PLATFORM=offscreen"
    echo "QT_QUICK_BACKEND=software"
    echo "QSG_RHI_BACKEND=software"
    echo "vendor_qt5=PENDING (no vendor Qt 5.4 runner in this gate)"
    echo "vm_integration=PENDING (external stock-init VM not run)"
    echo "adapter_qml_sha256:"
    sha256sum "$ADAPTER/"*.qml
    if [ "$MODE" = registry ]; then
        echo "staged_registry=$REGISTRY_ROOT/rw_data/scourge/ui/registry.json"
        sha256sum "$REGISTRY_ROOT/rw_data/scourge/ui/registry.json" \
                  "$REGISTRY_ROOT/rw_data/scourge/ui/layout.json"
    else
        echo "fixture_sha256:"
        sha256sum "$HERE/tests/adapter/fixtures/"*.json
    fi
} >"$OUT/environment.txt"

echo "PASS: production adapter Qt gate ($MODE); screenshots in $OUT"
echo "PENDING: vendor Qt 5.4 and external stock-init VM rendering; no car claim"
