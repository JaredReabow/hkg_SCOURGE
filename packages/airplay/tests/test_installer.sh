#!/bin/sh
# SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
# SPDX-License-Identifier: AGPL-3.0-only
# Host-side installer/restore smoke test with a fake vendor root and no systemd.
set -eu
HERE=$(cd "$(dirname "$0")" && pwd)
ROOT=$(cd "$HERE/.." && pwd)
REPO=$(cd "$ROOT/../.." && pwd)
PAYLOAD="$ROOT/out/usb"
TMP=$(mktemp -d "${TMPDIR:-/tmp}/airplay-installer-test.XXXXXX")
trap 'rm -rf "$TMP"' EXIT

[ -f "$PAYLOAD/manifest.md5" ] || {
    echo "build the payload first: sh packages/airplay/scripts/build_payload.sh" >&2
    exit 1
}
mkdir -p "$TMP/vendor/usr/bin" "$TMP/vendor/usr/lib/gstreamer-1.0" \
         "$TMP/vendor/app/lib" "$TMP/bin" "$TMP/root" "$TMP/usb" \
         "$TMP/etc/systemd/system" "$TMP/qml/qml_eco3.0/HomeScreen" \
         "$TMP/qml/qml_eco3.0/component"
cp "$ROOT/tests/fixtures/QHMI_HomeScreenMain_Advanced.qml" \
   "$TMP/qml/qml_eco3.0/HomeScreen/QHMI_HomeScreenMain_Advanced.qml"
for f in \
    usr/bin/gst-launch-1.0 usr/bin/gst-inspect-1.0 \
    usr/lib/gstreamer-1.0/libgstmfx.so \
    usr/lib/gstreamer-1.0/libgstlibav.so \
    usr/lib/gstreamer-1.0/libgstalsa.so \
    app/lib/libivi-window-manager-api.so.1 \
    app/lib/libdns_sd.so; do
    : > "$TMP/vendor/$f"
done
cat > "$TMP/bin/chsmack" <<'EOF'
#!/bin/sh
exit 0
EOF
cat > "$TMP/bin/getfattr" <<'EOF'
#!/bin/sh
echo "_"
EOF
chmod 755 "$TMP/bin/chsmack" "$TMP/bin/getfattr"
printf 'tmpfs %s ext4 rw 0 0\n' "$TMP/root" > "$TMP/mounts"
cp -R "$PAYLOAD"/. "$TMP/usb"/

export AIRPLAY_PATH="$TMP/bin:/bin:/usr/bin"
export PATH="$TMP/bin:$PATH"
export USB_DIR="$TMP/usb"
export AIRPLAY_RW_DIR="$TMP/rw_data/airplay"
export AIRPLAY_SERVICE="$TMP/etc/systemd/system/airplay-receiver.service"
export AIRPLAY_VENDOR_ROOT="$TMP/vendor"
export AIRPLAY_SMACK_SELF=_
export AIRPLAY_NO_SYSTEMD=1
export AIRPLAY_NO_DBUS=1
export AIRPLAY_UI=1
export AIRPLAY_QML_ROOT="$TMP/qml"
export INSTALL_IO_ROOT="$TMP/root"
export INSTALL_IO_MOUNTS="$TMP/mounts"

sh "$ROOT/scripts/run_stuff.sh"
grep -q 'status=OK' "$TMP/usb/run_stuff_result.txt" || {
    cat "$TMP/usb/run_stuff_result.txt" >&2
    echo "install did not report OK" >&2
    exit 1
}
for f in "$AIRPLAY_RW_DIR/bin/airplay-receiver" "$AIRPLAY_RW_DIR/bin/airplay-helper" \
         "$AIRPLAY_RW_DIR/config.json" "$AIRPLAY_SERVICE"; do
    [ -f "$f" ] || { echo "missing after install: $f" >&2; exit 1; }
done
grep -q '"video_policy": "always"' "$AIRPLAY_RW_DIR/config.json" || {
    echo "default policy does not disable the park gate" >&2
    exit 1
}
grep -q 'AIRPLAY_PAYLOAD_260128' \
    "$TMP/qml/qml_eco3.0/HomeScreen/QHMI_HomeScreenMain_Advanced.qml" || {
    echo "Advanced QML was not patched" >&2
    exit 1
}
[ -f "$TMP/qml/qml_eco3.0/HomeScreen/AirPlayPage.qml" ] || {
    echo "AirPlayPage was not installed" >&2
    exit 1
}
if grep -Eq 'setPolicy|Park only|audioFrames|policyOverrideAllowed|confirmAlways' \
        "$TMP/qml/qml_eco3.0/HomeScreen/AirPlayPage.qml"; then
    echo "legacy AirPlayPage still carries Park/policy or fake audio frames" >&2
    exit 1
fi
[ -f "$TMP/qml/airplay/airplay_icon_n.png" ] || {
    echo "AirPlay icon was not installed" >&2
    exit 1
}

# A tampered restore payload must fail before touching the working install.
cp "$TMP/usb/manifest.md5" "$TMP/manifest.good"
echo "00000000000000000000000000000000  payload/bin/airplay-receiver" >> "$TMP/usb/manifest.md5"
set +e
sh "$ROOT/scripts/run_stuff_restore.sh"
tamper_rc=$?
set -e
[ "$tamper_rc" -ne 0 ] || { echo "tampered restore returned success" >&2; exit 1; }
[ -f "$AIRPLAY_RW_DIR/bin/airplay-receiver" ] || {
    echo "tampered restore removed the working receiver" >&2
    exit 1
}
grep -q 'status=FAIL' "$TMP/usb/run_stuff_result.txt" || {
    echo "tampered restore did not report FAIL" >&2
    exit 1
}
cp "$TMP/manifest.good" "$TMP/usb/manifest.md5"

# Reinstall over an already-patched base must refresh the UI files even though
# the Advanced QML patch itself is skipped.
echo '// stale' > "$TMP/qml/qml_eco3.0/HomeScreen/AirPlayPage.qml"
sh "$ROOT/scripts/run_stuff.sh"
if grep -q '^// stale' "$TMP/qml/qml_eco3.0/HomeScreen/AirPlayPage.qml"; then
    echo "UI reinstall did not refresh AirPlayPage" >&2
    exit 1
fi
grep -q 'ui=already' "$TMP/usb/run_stuff_result.txt" || {
    echo "UI reinstall did not report already-patched" >&2
    exit 1
}

# A preserved config must be reflected in the result, not reported as defaults.
sed -e 's/"port": 7100/"port": 7123/' \
    -e 's/"surface_id": 4020/"surface_id": 4021/' \
    -e 's/"video_policy": "always"/"video_policy": "park_only"/' \
    -e 's/"pin": null/"pin": 3939/' \
    "$AIRPLAY_RW_DIR/config.json" > "$TMP/config.custom"
cp "$TMP/config.custom" "$AIRPLAY_RW_DIR/config.json"
sh "$ROOT/scripts/run_stuff.sh"
for expected in 'port=7123' 'surface=4021' 'policy=park_only' 'pin=3939'; do
    grep -q "$expected" "$TMP/usb/run_stuff_result.txt" || {
        echo "result does not report preserved $expected" >&2
        cat "$TMP/usb/run_stuff_result.txt" >&2
        exit 1
    }
done

AIRPLAY_UI=0 sh "$ROOT/scripts/run_stuff.sh"
if grep -q 'AIRPLAY_PAYLOAD_260128' \
    "$TMP/qml/qml_eco3.0/HomeScreen/QHMI_HomeScreenMain_Advanced.qml"; then
    echo "headless reinstall left the Advanced QML patched" >&2
    exit 1
fi
[ ! -f "$TMP/qml/qml_eco3.0/HomeScreen/AirPlayPage.qml" ] || {
    echo "headless reinstall left AirPlayPage installed" >&2
    exit 1
}
grep -q 'ui=removed' "$TMP/usb/run_stuff_result.txt" || {
    echo "headless reinstall did not report UI removal" >&2
    exit 1
}

sh "$ROOT/scripts/run_stuff_restore.sh"
[ ! -f "$AIRPLAY_RW_DIR/bin/airplay-receiver" ] || {
    echo "receiver survived restore" >&2
    exit 1
}
[ -f "$AIRPLAY_RW_DIR/config.json" ] || {
    echo "restore removed config without AIRPLAY_PURGE=1" >&2
    exit 1
}
if grep -q 'AIRPLAY_PAYLOAD_260128' \
    "$TMP/qml/qml_eco3.0/HomeScreen/QHMI_HomeScreenMain_Advanced.qml"; then
    echo "restore left the Advanced QML patched" >&2
    exit 1
fi
[ ! -f "$TMP/qml/qml_eco3.0/HomeScreen/AirPlayPage.qml" ] || {
    echo "restore left AirPlayPage installed" >&2
    exit 1
}
echo "airplay installer test: PASS"
