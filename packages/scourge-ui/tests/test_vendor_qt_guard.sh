#!/bin/sh
# SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
# SPDX-License-Identifier: AGPL-3.0-only
#
# Negative control for tests/test_vendor_qt.sh: a fake qmake claiming 5.4.2
# beside a non-5.4 qmlscene must SKIP, never PASS. The vendor version has to
# come from the selected runtime binary, not from a build-time tool.
set -eu
HERE=$(CDPATH= cd -- "$(dirname "$0")" && pwd)
SHIM=$(mktemp -d "${TMPDIR:-/tmp}/scourge-vendor-qt-guard.XXXXXX")
trap 'rm -rf "$SHIM"' EXIT INT TERM HUP
mkdir -p "$SHIM/bin" "$SHIM/out"

for tool in qmake qmake6; do
    cat >"$SHIM/bin/$tool" <<'EOF'
#!/bin/sh
if [ "${1:-}" = -query ] && [ "${2:-}" = QT_VERSION ]; then
    echo 5.4.2
    exit 0
fi
exit 1
EOF
    chmod +x "$SHIM/bin/$tool"
done

RUNTIME=""
for candidate in "$(command -v qmlscene 2>/dev/null || true)" \
        "$(command -v qml 2>/dev/null || true)" \
        /usr/lib/qt6/bin/qmlscene /usr/lib/qt6/bin/qml; do
    [ -n "$candidate" ] && [ -x "$candidate" ] || continue
    RUNTIME=$candidate
    break
done
[ -n "$RUNTIME" ] || {
    echo 'SKIP: no qmlscene/qml on this host to build the negative case from'
    exit 77
}

# A genuine 5.4 runtime is the positive case, not a negative one. OWN stays
# empty when the runtime cannot be identified, which makes the case unprovable
# rather than a failure.
OWN=$(QT_QPA_PLATFORM=offscreen timeout 8 "$RUNTIME" --verbose --quit \
    "$HERE/vendor/version.qml" 2>&1 || true)
case $OWN in
    *'Qt 5.4'*)
        echo "SKIP: $RUNTIME already is a vendor 5.4 runtime; the guard needs a non-5.4 one"
        exit 77
        ;;
esac

RC=0
OUTPUT=$(PATH="$SHIM/bin:$PATH" SCOURGE_VENDOR_QMLSCENE="$RUNTIME" \
    SCOURGE_VENDOR_QT_OUT="$SHIM/out" sh "$HERE/test_vendor_qt.sh" 2>&1) || RC=$?
printf '%s\n' "$OUTPUT"

case $OUTPUT in
    *'PASS: vendor-qt'*)
        if [ -z "$OWN" ]; then
            echo "SKIP: cannot prove $RUNTIME is not vendor 5.4; negative case unprovable"
            exit 77
        fi
        echo "FAIL: a fake qmake 5.4.2 authorized a pass on $RUNTIME"
        exit 1
        ;;
esac
[ "$RC" -ne 0 ] || {
    echo "FAIL: probe exited 0 without a pass line on $RUNTIME"
    exit 1
}

echo "PASS: fake qmake 5.4.2 beside $RUNTIME stays non-pass (exit $RC)"
