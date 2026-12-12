#!/bin/sh
# SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
# SPDX-License-Identifier: AGPL-3.0-only
# TARGET: Gen5W_L EU 260128; vendor Qt 5.4 runtime in the usable VM (docs/22).
#
# Vendor-Qt probe for the SCOURGE five-rail overlay. It evaluates the shipped
# overlay with the vendor Qt 5.4 `qmlscene` and grabs a frame, so an
# incompatible QML construct shows up as the exact engine error instead of a
# guess. The vendor singletons (AppHomeModel, ConstantModel, defineModel,
# HMIEVENTS, AppHome_Enum) are provided by the AppHomeScreen host binary, not by
# `qmlscene`, so they are stubbed here exactly as tests/test_qt_runtime.sh does.
# A pass therefore means "the vendor engine loads, binds and paints this QML";
# it is not AppHomeScreen host fidelity and not a car result.
#
# The version that authorizes a pass is read from the selected binary itself:
# `--verbose --quit` on tests/vendor/version.qml, then -v/--version, then its
# linked QtQuick library. qmake is logged for context only - it never authorizes
# a pass, and a qmake/runtime disagreement is a SKIP - so a qmake reporting 5.4
# beside a Qt 6 qmlscene cannot produce PASS (tests/test_vendor_qt_guard.sh is
# the negative control for exactly that).
#
# The vendor runtime only exists inside the usable VM, so run this probe there
# with SCOURGE_VM=1 (and the checkout on the harness share, e.g. /media/host):
#   SCOURGE_VM=1 sh packages/scourge-ui/tests/test_vendor_qt.sh
# Like tools/vm/probes/*, the probe executes guest-side and does not drive the
# VM over ssh; "reachable" means the vendor qmlscene and AppHomeScreen tree are
# present. On any other host it can only SKIP, and a Qt 6 runtime never PASSes.
#
# Exit: 0 PASS, 77 SKIP, 1 FAIL.
set -eu

HERE=$(CDPATH= cd -- "$(dirname "$0")" && pwd)
PKG=$(CDPATH= cd -- "$HERE/.." && pwd)
if [ ! -d "$PKG/tests/qt" ] && [ -d "${SCOURGE_UI_SHARE:-/media/host}/packages/scourge-ui/tests/qt" ]; then
    PKG=$(CDPATH= cd -- "${SCOURGE_UI_SHARE:-/media/host}/packages/scourge-ui" && pwd)
fi
OUT=${SCOURGE_VENDOR_QT_OUT:-/tmp/opencode/scourge-app-vendor}
WIDTH=1920
HEIGHT=720
MENUBAR=90
PAGE_HEIGHT=$((HEIGHT - MENUBAR))
QMLSCENE=""
MODE=host
VENDOR_QML=${SCOURGE_VENDOR_QML_ROOT:-/app/share/AppHomeScreen/qml_eco3.0}
TO=env
command -v timeout >/dev/null 2>&1 && TO="timeout 60"
VTO=env
command -v timeout >/dev/null 2>&1 && VTO="timeout 8"
PNG_W=""
PNG_H=""
PNG_SIZE=""

skip() {
    echo "$1"
    [ $# -lt 2 ] || echo "reason: $2"
    exit 77
}

fail() {
    echo "FAIL: $1"
    exit 1
}

# A version pulled out of runtime text: "Qt 6.12.1 ...", "Qml Runtime 6.12.1"
# or a bare trailing version. Only used on output the selected binary produced.
parse_version() {
    v=$(sed -n 's/.*[Qq]t[ /]\([0-9][0-9]*\.[0-9][0-9]*\(\.[0-9][0-9]*\)\{0,1\}\).*/\1/p' | head -n 1)
    if [ -z "$v" ]; then
        v=$(sed -n 's/.*[[:space:]]\([0-9][0-9]*\.[0-9][0-9]*\.[0-9][0-9]*\).*/\1/p' | head -n 1)
    fi
    [ -z "$v" ] || printf '%s\n' "$v"
}

major_minor() {
    case $1 in
        *.*) printf '%s\n' "${1%%.*}.$(printf '%s\n' "${1#*.}" | cut -d. -f1)" ;;
        *) printf '%s\n' "$1" ;;
    esac
}

# The runtime's own report. `--verbose` prints "Qt <version> (...)" and the QML
# file asks for Qt.application.version as well; some vendor builds ignore both
# flags, so -v/--version is tried next.
runtime_version() {
    bin=$1
    raw=$(QT_QPA_PLATFORM=offscreen $VTO "$bin" --verbose --quit "$HERE/vendor/version.qml" \
        </dev/null 2>&1 || true)
    v=$(printf '%s\n' "$raw" | parse_version)
    [ -z "$v" ] || { printf '%s\n' "$v"; return 0; }
    for flag in -v --version; do
        raw=$(QT_QPA_PLATFORM=offscreen $VTO "$bin" "$flag" </dev/null 2>&1 || true)
        v=$(printf '%s\n' "$raw" | parse_version)
        [ -z "$v" ] || { printf '%s\n' "$v"; return 0; }
    done
}

# Still the selected binary: the QtQuick library it is linked against. The
# versioned file name (libQt5Quick.so.5.4.2) gives the minor that the soname
# alone does not.
linkage_version() {
    bin=$1
    lib=$(ldd "$bin" 2>/dev/null \
        | sed -n 's/.*=> \(.*libQt[0-9]Quick\.so\.[0-9][0-9]*\).*/\1/p' | head -n 1 || true)
    [ -n "$lib" ] || return 0
    real=$(readlink -f "$lib" 2>/dev/null || true)
    printf '%s\n' "$(basename "${real:-$lib}")" \
        | sed -n 's/^libQt[0-9]Quick\.so\.\([0-9][0-9]*\.[0-9][0-9]*\(\.[0-9][0-9]*\)\{0,1\}\)$/\1/p'
}

# Build-time tool: annotation for the log, never an authorization.
qmake_version() {
    for qmake in qmake6 qmake; do
        command -v "$qmake" >/dev/null 2>&1 || continue
        v=$("$qmake" -query QT_VERSION 2>/dev/null | head -n 1 || true)
        case $v in [0-9]*) printf '%s\n' "$v"; return 0 ;; esac
    done
}

# Verdict helpers for the captured PNG: signature, exact page size, and a size
# floor so a blank or truncated grab cannot pass.
png_ok() {
    file=$1
    [ -s "$file" ] || return 1
    sig=$(dd if="$file" bs=1 count=8 2>/dev/null | od -An -tx1 | tr -d ' \n')
    [ "$sig" = "89504e470d0a1a0a" ] || return 1
    set -- $(dd if="$file" bs=1 skip=16 count=8 2>/dev/null | od -An -tu1)
    [ $# -eq 8 ] || return 1
    PNG_W=$(( $1 * 16777216 + $2 * 65536 + $3 * 256 + $4 ))
    PNG_H=$(( $5 * 16777216 + $6 * 65536 + $7 * 256 + $8 ))
    PNG_SIZE=$(wc -c <"$file")
    [ "$PNG_W" = "$WIDTH" ] && [ "$PNG_H" = "$PAGE_HEIGHT" ] && [ "$PNG_SIZE" -ge 4096 ]
}

sha256_of() {
    if command -v sha256sum >/dev/null 2>&1; then
        sha256sum "$1" | cut -d' ' -f1
    elif command -v shasum >/dev/null 2>&1; then
        shasum -a 256 "$1" | cut -d' ' -f1
    else
        return 1
    fi
}

run_attempt() {
    label=$1
    platform=$2
    backend=$3
    log="$WORK/attempt-$label.log"
    rm -f "$OUTFILE"
    PNG_W=""
    PNG_H=""
    PNG_SIZE=""
    # The subshell's own stderr goes to /dev/null: a runtime that aborts on a
    # QML error would otherwise print a shell "Aborted" line over the verdict.
    if [ -n "$backend" ]; then
        ( cd "$WORK" && QT_QPA_PLATFORM="$platform" QT_QUICK_BACKEND="$backend" \
            $TO "$QMLSCENE" "$WORK/VendorProbe.qml" >"$log" 2>&1 ) 2>/dev/null || true
    else
        ( cd "$WORK" && QT_QPA_PLATFORM="$platform" \
            $TO "$QMLSCENE" "$WORK/VendorProbe.qml" >"$log" 2>&1 ) 2>/dev/null || true
    fi
}

# ---- runtime ---------------------------------------------------------------
if [ "${SCOURGE_VM:-0}" = 1 ]; then
    VENDOR_BIN=${SCOURGE_VENDOR_QMLSCENE:-/usr/bin/qt5/qmlscene}
    if [ -x "$VENDOR_BIN" ] && [ -d "$VENDOR_QML" ]; then
        QMLSCENE=$VENDOR_BIN
        MODE=vm
        LD_LIBRARY_PATH=/app/lib:/usr/lib${LD_LIBRARY_PATH:+:$LD_LIBRARY_PATH}
        export LD_LIBRARY_PATH
    else
        skip 'SKIP: needs the usable VM' \
            "SCOURGE_VM=1 but the vendor runtime ($VENDOR_BIN, $VENDOR_QML) is not present"
    fi
else
    for candidate in "${SCOURGE_VENDOR_QMLSCENE:-}" \
            "$(command -v qmlscene 2>/dev/null || true)" \
            "$(command -v qml 2>/dev/null || true)" \
            /usr/lib/qt5/bin/qmlscene /usr/lib/qt5/bin/qml \
            /usr/lib/qt6/bin/qmlscene /usr/lib/qt6/bin/qml; do
        [ -n "$candidate" ] && [ -x "$candidate" ] || continue
        QMLSCENE=$candidate
        break
    done
    [ -n "$QMLSCENE" ] || skip 'SKIP: needs the usable VM' \
        'no qmlscene/qml on this host; the vendor Qt 5.4 runtime lives in the usable VM'
fi

# ---- version gate: the selected binary only --------------------------------
VERSION=$(runtime_version "$QMLSCENE")
LINKED=$(linkage_version "$QMLSCENE")
QMAKE=$(qmake_version)
if [ -n "$VERSION" ]; then
    SOURCE=runtime
else
    VERSION=$LINKED
    SOURCE=linkage
fi

[ -n "$VERSION" ] || skip 'SKIP: vendor Qt 5.4 not available (found Qt unknown)' \
    "neither --verbose/--version nor the linked QtQuick library of $QMLSCENE reports a version"
case $(major_minor "$VERSION") in
    5.4) : ;;
    *) skip "SKIP: vendor Qt 5.4 not available (found Qt $VERSION)" \
        "$QMLSCENE reports Qt $VERSION ($SOURCE); only the vendor 5.4 runtime may pass" ;;
esac
if [ -n "$LINKED" ] && [ "$(major_minor "$LINKED")" != "$(major_minor "$VERSION")" ]; then
    fail "runtime reports Qt $VERSION but is linked against QtQuick $LINKED"
fi
if [ -n "$QMAKE" ] && [ "$(major_minor "$QMAKE")" != "$(major_minor "$VERSION")" ]; then
    skip "SKIP: qmake/runtime disagreement (qmake $QMAKE, runtime $VERSION)" \
        'qmake is a build-time tool and cannot authorize a vendor-Qt pass'
fi

[ -d "$PKG/tests/qt/stubs" ] || skip 'SKIP: needs the repository tree' \
    "vendor-singleton stubs are missing from $PKG/tests/qt; run from a checkout or the harness share"

SRC=${SCOURGE_VENDOR_QML_SRC:-$PKG/artifacts/qml/AppHomeScreen/qml_eco3.0}
if [ ! -f "$SRC/HomeScreen/ScourgePage.qml" ] && [ -f "$VENDOR_QML/HomeScreen/ScourgePage.qml" ]; then
    SRC=$VENDOR_QML
fi
[ -f "$SRC/HomeScreen/ScourgePage.qml" ] || skip 'SKIP: needs the usable VM' \
    "overlay QML not found in $SRC (repo artifacts or the installed AppHomeScreen tree)"

# ---- work tree -------------------------------------------------------------
WORK=$(mktemp -d "${TMPDIR:-/tmp}/scourge-vendor-qt.XXXXXX")
trap 'rm -rf "$WORK"' EXIT INT TERM HUP
mkdir -p "$WORK/component" "$OUT"
cp -R "$PKG/tests/qt/common" "$WORK/component/common"
cp -R "$PKG/tests/qt/common" "$WORK/common"
cp -R "$PKG/tests/qt/stubs" "$WORK/stubs"
cp -R "$SRC/component/scourge" "$WORK/component/scourge"
cp "$SRC/component/ScourgeTile.qml" "$WORK/ScourgeTile.qml"
cp "$SRC/HomeScreen/ScourgePage.qml" "$WORK/ScourgePage.qml"

# The Qt 6 gate bumps the imports to 6.0; the vendor probe keeps 2.0 and only
# adds the stub import plus the device constants the host binary would supply.
rewrite() {
    src=$1
    dst=$2
    stub=$3
    sed -e '/^import HMIEVENTS/d' \
        -e '/^import AppHome_Enum/d' \
        -e 's|import "\.\./component/common"|import "component/common"|' \
        -e 's|import "\.\./component/scourge/prefs"|import "component/scourge/prefs"|' \
        -e 's|import "\.\./component/scourge"|import "component/scourge"|' \
        -e "s|^import QtQuick 2.0\$|import QtQuick 2.0\nimport \"$stub\"|" \
        -e "s|DEVICE_WIDTH|$WIDTH|g" \
        -e "s|DEVICE_HEIGHT|$HEIGHT|g" \
        -e "s|ConstantModel.SCREEN_WIDTH|$WIDTH|g" \
        -e "s|ConstantModel.MENU_BAR_Y|$MENUBAR|g" \
        -e 's|ConstantModel.FONT_SIZE_39|39|g' \
        -e 's|defineModel.home_bg_icon_n|""|g' \
        -e 's|defineModel.home_bg_icon_p|""|g' \
        "$src" > "$dst"
}

for dir in "$WORK/stubs" "$WORK/common" "$WORK/component/common"; do
    for f in "$dir"/*.qml; do
        sed 's|^import QtQuick 6.0$|import QtQuick 2.0|' "$f" > "$f.tmp"
        mv "$f.tmp" "$f"
    done
done
rewrite "$WORK/ScourgePage.qml" "$WORK/ScourgePage.qml.tmp" stubs
mv "$WORK/ScourgePage.qml.tmp" "$WORK/ScourgePage.qml"
rewrite "$WORK/ScourgeTile.qml" "$WORK/ScourgeTile.qml.tmp" stubs
mv "$WORK/ScourgeTile.qml.tmp" "$WORK/ScourgeTile.qml"
for f in "$WORK"/component/scourge/*.qml; do
    rewrite "$f" "$f.tmp" ../../stubs
    mv "$f.tmp" "$f"
done
sed -i '/QML_Handler\.qmlSendEvtKey/d' "$WORK/ScourgeTile.qml"
ICON="$SRC/assets/scourge/scourge_icon_n.png"
[ -f "$ICON" ] || ICON="$PKG/artifacts/assets/scourge/scourge_icon_n.png"
sed -i "s|file:///app/share/AppHomeScreen/scourge/scourge_icon_n.png|file://$ICON|" \
    "$WORK/ScourgeTile.qml"
sed -e "s|@WIDTH@|$WIDTH|g" -e "s|@HEIGHT@|$HEIGHT|g" \
    -e "s|@OUT@|$OUT/vendor-qt.png|g" \
    "$HERE/vendor/VendorProbe.qml" > "$WORK/VendorProbe.qml"

# ---- run -------------------------------------------------------------------
OUTFILE="$OUT/vendor-qt.png"
SELECTED=""

ATTEMPTS='software offscreen eglfs'
[ -n "${WAYLAND_DISPLAY:-}" ] && ATTEMPTS="wayland $ATTEMPTS"
for label in $ATTEMPTS; do
    case $label in
        wayland) run_attempt "$label" wayland "" ;;
        software) run_attempt "$label" offscreen software ;;
        offscreen) run_attempt "$label" offscreen "" ;;
        eglfs) run_attempt "$label" eglfs "" ;;
    esac
    if png_ok "$OUTFILE"; then
        SELECTED=$label
        break
    fi
done

if [ -z "$SELECTED" ]; then
    ERRORS=$(grep -hE '\.qml:[0-9]+(:[0-9]+)?:' "$WORK"/attempt-*.log 2>/dev/null \
        | awk '!seen[$0]++' | head -n 12 || true)
    if [ -n "$ERRORS" ]; then
        echo 'qml-error:'
        printf '%s\n' "$ERRORS"
    fi
    if printf '%s\n' "$ERRORS" | grep -qE '(ScourgePage|ScourgeTile|Scourge[A-Za-z]*)\.qml:[0-9]+'; then
        fail "vendor Qt $VERSION rejected the overlay QML (see qml-error above)"
    fi
    SURFACE=$(grep -hE 'EGL|OpenGL|EGLFS|platform plugin|Could not|Cannot|cannot' \
        "$WORK"/attempt-*.log 2>/dev/null | head -n 6 || true)
    if [ -n "$SURFACE" ]; then
        echo 'surface-error:'
        printf '%s\n' "$SURFACE"
    else
        echo 'runtime-log:'
        tail -n 8 "$WORK"/attempt-software.log 2>/dev/null || true
    fi
    if [ -n "$PNG_W" ]; then
        fail "vendor Qt $VERSION grabbed ${PNG_W}x${PNG_H} (${PNG_SIZE} bytes), expected ${WIDTH}x${PAGE_HEIGHT}"
    fi
    skip "SKIP: vendor Qt $VERSION could not create an offscreen surface" \
        'no QML error and no screenshot; the usable VM needs a working GL/offscreen path'
fi

SHA256=$(sha256_of "$OUTFILE") || skip 'SKIP: no sha256 tool' \
    'sha256sum/shasum missing; the pass line requires the screenshot hash'

{
    echo "runtime: $QMLSCENE"
    echo "mode: $MODE ($SELECTED)"
    echo "qt-version: $VERSION ($SOURCE)"
    echo "qt-version-annotation: qmake ${QMAKE:-unknown}, linked QtQuick ${LINKED:-unknown}"
    echo "window: ${WIDTH}x${HEIGHT}"
    echo "page: ${PNG_W}x${PNG_H}"
    echo "screenshot: $OUTFILE"
    echo "sha256: $SHA256"
} >"$OUT/vendor-qt-report.txt"

echo "runtime: $QMLSCENE ($MODE)"
echo "qt-version: $VERSION ($SOURCE)"
echo "surface: $SELECTED"
echo "screen: ${WIDTH}x${HEIGHT} page: ${PNG_W}x${PNG_H}"
echo "screenshot: $OUTFILE ($PNG_SIZE bytes)"
echo "report: $OUT/vendor-qt-report.txt"
echo "PASS: vendor-qt $VERSION $SHA256"
