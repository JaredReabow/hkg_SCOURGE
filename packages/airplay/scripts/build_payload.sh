#!/bin/sh
# SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
# SPDX-License-Identifier: AGPL-3.0-only
# TARGET: Ioniq 5 Gen5W_L EU 260128.
# Assemble the AirPlay USB payload. The Rust binary is built from the pinned
# toolchain; the helper is linked against the owner's vendor rootfs.
set -eu
HERE=$(cd "$(dirname "$0")" && pwd)
ROOT=$(cd "$HERE/.." && pwd)
REPO=$(cd "$ROOT/../.." && pwd)
OUT=${1:-"$ROOT/out/usb"}
VERSION=$(sed -n 's/^version = "\(.*\)"/\1/p' "$ROOT/app/Cargo.toml" | head -1)
[ -n "$VERSION" ] || VERSION=0.1.0
ROOTFS=${SCOURGE_ROOTFS:-${IONIQ_ROOTFS:-$REPO/work/rootfs}}

if [ ! -f "$ROOT/build/airplay-receiver" ]; then
    echo "== building Rust receiver"
    sh "$HERE/build_rust.sh"
fi
if [ ! -f "$ROOT/build/airplay-helper" ]; then
    echo "== building vendor helper"
    sh "$HERE/build_helper.sh"
fi
if [ ! -f "$ROOT/artifacts/assets/airplay/airplay_icon_n.png" ]; then
    echo "== generating AirPlay icon"
    python3 "$HERE/make_icons.py"
fi

rm -rf "$OUT"
mkdir -p "$OUT/payload/bin" "$OUT/payload/systemd" "$OUT/payload/config" \
         "$OUT/payload/lib" "$OUT/payload/licenses" "$OUT/payload/ref" \
         "$OUT/backup_current" \
         "$OUT/payload/qml/AppHomeScreen/qml_eco3.0/HomeScreen" \
         "$OUT/payload/qml/AppHomeScreen/qml_eco3.0/component" \
         "$OUT/payload/assets/airplay"
stock_adv="$ROOTFS/app/share/AppHomeScreen/qml_eco3.0/HomeScreen/QHMI_HomeScreenMain_Advanced.qml"
if [ -f "$stock_adv" ]; then
    md5sum "$stock_adv" | awk '{print $1}' > "$OUT/payload/ref/stock_advanced.md5"
else
    echo "WARNING: stock Advanced.qml not found at $stock_adv; installer will reject unknown bases" >&2
fi
cp -f "$ROOT/build/airplay-receiver" "$OUT/payload/bin/airplay-receiver"
cp -f "$ROOT/build/airplay-helper" "$OUT/payload/bin/airplay-helper"
cp -f "$ROOT/artifacts/systemd/airplay-receiver.legacy.service" \
      "$OUT/payload/systemd/airplay-receiver.service"
cp -f "$ROOT/artifacts/config/airplay.json.example" "$OUT/payload/config/"
cp -f "$ROOT/artifacts/qml/AppHomeScreen/qml_eco3.0/HomeScreen/AirPlayPage.qml" \
      "$OUT/payload/qml/AppHomeScreen/qml_eco3.0/HomeScreen/"
cp -f "$ROOT/artifacts/qml/AppHomeScreen/qml_eco3.0/component/AirPlayTile.qml" \
      "$OUT/payload/qml/AppHomeScreen/qml_eco3.0/component/"
cp -f "$ROOT/artifacts/assets/airplay/"*.png "$OUT/payload/assets/airplay/"
cp -f "$ROOT/scripts/patch_advanced.sh" "$OUT/payload/lib/"
cp -f "$REPO/packages/common/install_io.sh" "$OUT/payload/lib/"
cp -f "$ROOT/docs/THIRD_PARTY_NOTICES.md" "$OUT/payload/licenses/"
if [ -f "$REPO/third_party/rust/vendor/airplay/rust-airplay/LICENSE" ]; then
    cp -f "$REPO/third_party/rust/vendor/airplay/rust-airplay/LICENSE" \
          "$OUT/payload/licenses/rust-airplay-LICENSE.txt"
fi
printf '%s\n' "$VERSION" > "$OUT/payload/version"
printf '%s\n' "$VERSION" > "$OUT/VERSION"
chmod 0755 "$OUT/payload/bin/airplay-receiver" "$OUT/payload/bin/airplay-helper"

cp -f "$ROOT/scripts/run_stuff.sh" "$OUT/run_stuff.sh"
cp -f "$ROOT/scripts/run_stuff_restore.sh" "$OUT/run_stuff_restore.sh"
cp -f "$ROOT/scripts/run_stuff_diag.sh" "$OUT/run_stuff_diag.sh"
cp -f "$ROOT/scripts/run_stuff.sh" "$OUT/do_stuff.sh"
cp -f "$ROOT/scripts/run_stuff_restore.sh" "$OUT/do_stuff_restore.sh"
cp -f "$ROOT/scripts/run_stuff_diag.sh" "$OUT/do_stuff_diag.sh"
chmod 0755 "$OUT"/run_stuff*.sh "$OUT"/do_stuff*.sh

cat > "$OUT/README.txt" <<'EOF'
SCOURGE AirPlay receiver - EXPERIMENTAL / CAR VALIDATION PENDING

This is the M1/M3 WIP branch payload. It is not a finished product and it is
not merged into the main SCOURGE tree.

Install:
  1. Copy the whole contents of this USB tree to the root of a FAT/exFAT
     stick (use cp -R or rsync -r).
  2. Plug it into the head unit. The initial-root failsafe runs run_stuff.sh
     as root.
  3. Read run_stuff_result.txt on the stick.

The package installs:
  /rw_data/airplay/bin/airplay-receiver   static-musl Rust daemon
  /rw_data/airplay/bin/airplay-helper     vendor-glibc mDNS/ivi helper
  /rw_data/airplay/config.json            created only when absent
  /etc/systemd/system/airplay-receiver.service

Default behavior:
  - name: IONIQ5 AirPlay, control port 7100, ivi surface 4020
  - no AirPlay PIN (the WPA2 AP is the gate)
  - video policy: park_only (video is blocked unless the Battery daemon's
    fresh status says the car is in Park). Set "video_policy": "always" only
    as an explicit owner override.
  - audio: media_mixer; video: mfxdecode -> mfxsink; no HLS by default.

On the iPhone: Control Center > Screen Mirroring > IONIQ5 AirPlay.

Restore:
  Copy run_stuff_restore.sh (or do_stuff_restore.sh) over the loader name and
  plug the stick in. App data/config/logs are preserved unless
  AIRPLAY_PURGE=1 is exported.

Diagnostics:
  Use run_stuff_diag.sh; it writes airplay_diag.txt to the stick. Review it
  before sharing (it contains local addresses and process listings).

The default install also adds the M3 status UI:
  /app/share/AppHomeScreen/qml_eco3.0/HomeScreen/AirPlayPage.qml
  /app/share/AppHomeScreen/qml_eco3.0/component/AirPlayTile.qml
  /app/share/AppHomeScreen/airplay/airplay_icon_{n,d}.png
  and patches the current Advanced home QML to host the tile/overlay.
Set AIRPLAY_UI=0 for the headless receiver only (a previous UI patch is
removed when its backup is available).

This package does not flash firmware and does not patch the updater,
bootloader or partitions. The car must be parked and off-road for any
installation or test that touches the head unit.
EOF

( cd "$OUT" && find payload -type f -print0 | sort -z | xargs -0 md5sum > manifest.md5 )
echo "wrote $OUT"
echo "version $VERSION"
