#!/bin/sh
# SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
# SPDX-License-Identifier: AGPL-3.0-only
# TARGET: Gen5W_L EU 260128
# Build the schema-2 `wifi` bundle from the frozen Wifi1b inputs.
#
# Usage:
#   SCOURGE_DROPBEAR=/path/to/dropbearmulti \
#   SCOURGE_WIFI_SIGN_KEY=/path/to/ed25519.pem SCOURGE_WIFI_KEY_ID=owner-dev \
#   sh scripts/build_bundle.sh [--out DIR]
#
# The migration profile needs the owner's captured Wifi1b inventory:
#   --prior-map map.json  or  --legacy-inventory captured.inventory.tsv
# `--test-priors` and `--unsigned` are offline-test escapes recorded in
# build.json and README.txt.
set -eu

HERE=$(CDPATH= cd -- "$(dirname "$0")" && pwd)
PKG=$(CDPATH= cd -- "$HERE/.." && pwd)
LEGACY=$(CDPATH= cd -- "$PKG/.." && pwd)
ROOT=$(CDPATH= cd -- "$LEGACY/../.." && pwd)
OUT=""
PROFILE="fresh"
PRIOR_MAP="${SCOURGE_WIFI_PRIOR_MAP:-}"
LEGACY_INVENTORY="${SCOURGE_WIFI_LEGACY_INVENTORY:-}"
TEST_PRIORS=0
UNSIGNED=0
SIGN_KEY="${SCOURGE_WIFI_SIGN_KEY:-}"
KEY_ID="${SCOURGE_WIFI_KEY_ID:-}"

while [ $# -gt 0 ]; do
    case "$1" in
        --out) OUT="$2"; shift 2 ;;
        --profile) PROFILE="$2"; shift 2 ;;
        --prior-map) PRIOR_MAP="$2"; shift 2 ;;
        --legacy-inventory) LEGACY_INVENTORY="$2"; shift 2 ;;
        --test-priors) TEST_PRIORS=1; shift ;;
        --unsigned) UNSIGNED=1; shift ;;
        --dropbear) SCOURGE_DROPBEAR="$2"; shift 2 ;;
        --sign-key) SIGN_KEY="$2"; shift 2 ;;
        --key-id) KEY_ID="$2"; shift 2 ;;
        -h|--help) sed -n '2,20p' "$0"; exit 0 ;;
        *) echo "unknown option: $1" >&2; exit 2 ;;
    esac
done

case "$PROFILE" in fresh|migrate) : ;; *) echo "invalid profile: $PROFILE" >&2; exit 2 ;; esac
[ -n "$OUT" ] || OUT="$PKG/out/bundle-$PROFILE"
DROPBEAR="${SCOURGE_DROPBEAR:-}"
[ -n "$DROPBEAR" ] || { echo "ERROR: set SCOURGE_DROPBEAR to an owner-built static dropbearmulti" >&2; exit 2; }
[ -f "$DROPBEAR" ] || { echo "ERROR: dropbearmulti not found: $DROPBEAR" >&2; exit 2; }
if [ "$PROFILE" = migrate ] && [ "$TEST_PRIORS" != 1 ] && \
   [ -z "$PRIOR_MAP" ] && [ -z "$LEGACY_INVENTORY" ]; then
    echo "ERROR: migrate profile needs a captured Wifi1b inventory (--prior-map or --legacy-inventory)" >&2
    exit 2
fi
if [ "$UNSIGNED" != 1 ]; then
    [ -n "$SIGN_KEY" ] && [ -n "$KEY_ID" ] || {
        echo "ERROR: signing needs SCOURGE_WIFI_SIGN_KEY and SCOURGE_WIFI_KEY_ID" >&2
        echo "       (use --unsigned only for local tests)" >&2
        exit 2
    }
    [ -f "$SIGN_KEY" ] || { echo "ERROR: signing key not found: $SIGN_KEY" >&2; exit 2; }
fi

BUILD="$PKG/out/build"
SRC="$BUILD/src"
PAYLOAD="$OUT/payload"
rm -rf "$OUT" "$BUILD"
mkdir -p "$BUILD" "$PAYLOAD/bin" "$PAYLOAD/config" "$PAYLOAD/systemd" \
         "$PAYLOAD/qml/assets" "$PAYLOAD/migrate" "$PAYLOAD/inventory" \
         "$PAYLOAD/meta" "$PAYLOAD/licenses" "$PAYLOAD/catalog"

HTTP_PORT=$(python3 -c 'import json,sys; print(json.load(open(sys.argv[1]))["ports"]["http"])' "$PKG/package.json")
SSH_PORT=$(python3 -c 'import json,sys; print(json.load(open(sys.argv[1]))["ports"]["ssh"])' "$PKG/package.json")
GENERATION=$(python3 -c 'import json,sys; print(json.load(open(sys.argv[1]))["package_generation"])' "$PKG/package.json")
VERSION=$(python3 -c 'import json,sys; print(json.load(open(sys.argv[1]))["version"])' "$PKG/package.json")
BUILD_ID=$(python3 "$PKG/scripts/build_id.py" --package "$PKG")

echo "== source rename =="
python3 "$PKG/scripts/rename_source.py" --legacy-root "$LEGACY" --out "$SRC" \
    > "$BUILD/rename-report.json"

echo "== daemon build =="
make -C "$SRC" COMMON_DIR="$ROOT/packages/common" BUILD_ID="$BUILD_ID" \
     HTTP_PORT="$HTTP_PORT" SSH_PORT="$SSH_PORT"

echo "== icons =="
python3 "$PKG/scripts/make_icons.py" --out "$BUILD/assets"

echo "== payload =="
cp -f "$SRC/wifi_daemon" "$PAYLOAD/bin/wifi_daemon"
cp -f "$DROPBEAR" "$PAYLOAD/bin/dropbearmulti"
chmod 755 "$PAYLOAD/bin/wifi_daemon" "$PAYLOAD/bin/dropbearmulti"
if command -v file >/dev/null 2>&1; then
    desc=$(file -b "$PAYLOAD/bin/dropbearmulti" 2>/dev/null || true)
    case "$desc" in
        *dynamically\ linked*) echo "ERROR: dropbearmulti is dynamically linked" >&2; exit 1 ;;
    esac
fi
python3 - "$PKG/package.json" "$PAYLOAD/config/ports.json" "$BUILD_ID" <<'PY'
import json, sys
package = json.load(open(sys.argv[1], encoding="utf-8"))
out = {
    "http": package["ports"]["http"],
    "ssh": package["ports"]["ssh"],
    "generation": package["package_generation"],
    "build_id": sys.argv[3],
}
open(sys.argv[2], "w", encoding="utf-8").write(json.dumps(out, indent=2, sort_keys=True) + "\n")
PY
sed "s/@HTTP_PORT@/$HTTP_PORT/g" "$PKG/systemd/wifi-daemon.service.in" \
    > "$PAYLOAD/systemd/wifi-daemon.service"
cp -f "$PKG/systemd/60-wifi-foreground.conf" "$PAYLOAD/systemd/"
cp -f "$PKG/systemd/60-connman-nodevice.conf" "$PAYLOAD/systemd/"
cp -f "$PKG/qml/AppHomeScreen/qml_eco3.0/HomeScreen/scourge-packages/wifi/Page.qml" "$PAYLOAD/qml/Page.qml"
cp -f "$PKG/qml/AppHomeScreen/qml_eco3.0/component/scourge-packages/wifi/Tile.qml" "$PAYLOAD/qml/Tile.qml"
cp -f "$PKG/qml/AppHomeScreen/qml_eco3.0/component/scourge-packages/wifi/WifiSwitch.qml" "$PAYLOAD/qml/WifiSwitch.qml"
cp -f "$PKG/qml/AppHomeScreen/qml_eco3.0/component/scourge-packages/wifi/WifiButton.qml" "$PAYLOAD/qml/WifiButton.qml"
cp -f "$BUILD/assets/wifi_icon_n.png" "$BUILD/assets/wifi_icon_d.png" "$PAYLOAD/qml/assets/"
cp -f "$PKG/migrate/wifi_migrate.sh" "$PAYLOAD/migrate/wifi_migrate.sh"
chmod 755 "$PAYLOAD/migrate/wifi_migrate.sh"
python3 - "$LEGACY/wifi1b.txt.sample" "$PAYLOAD/wifi.txt.sample" "$SSH_PORT" <<'PY'
import sys
from pathlib import Path
text = Path(sys.argv[1]).read_text(encoding="utf-8")
text = text.replace("Wifi1b", "WiFi").replace("WiFi 1b", "WiFi")
text = text.replace("2224", sys.argv[3])
Path(sys.argv[2]).write_text(text, encoding="utf-8")
PY
printf 'ID=wifi\nVERSION=%s\nLINEAGE=scourge.wifi\nGENERATION=%s\nHTTP_PORT=%s\nSSH_PORT=%s\nPROFILE=%s\nBUILD_ID=%s\n' \
    "$VERSION" "$GENERATION" "$HTTP_PORT" "$SSH_PORT" "$PROFILE" "$BUILD_ID" \
    > "$PAYLOAD/meta/package.env"

# Optional third-party licence only; never vendor source.
LICENSE=""
for candidate in "${SCOURGE_DROPBEAR_LICENSE:-}" \
                 "$ROOT/third_party/dropbear/LICENSE" \
                 "$ROOT/third_party/dropbear/COPYING"; do
    [ -n "$candidate" ] || continue
    [ -f "$candidate" ] || continue
    LICENSE="$candidate"
    break
done
if [ -n "$LICENSE" ]; then
    cp -f "$LICENSE" "$PAYLOAD/licenses/dropbear-LICENSE"
else
    echo "note: no dropbear licence found; omitting the optional licence payload" >&2
fi

if [ -n "$LEGACY_INVENTORY" ]; then
    [ -f "$LEGACY_INVENTORY" ] || { echo "ERROR: inventory not found: $LEGACY_INVENTORY" >&2; exit 2; }
    cp -f "$LEGACY_INVENTORY" "$PAYLOAD/inventory/wifi1b.inventory.tsv"
    INVENTORY="$PAYLOAD/inventory/wifi1b.inventory.tsv"
else
    INVENTORY_ARGS="--out $PAYLOAD/inventory/wifi1b.inventory.tsv"
    if [ -n "$PRIOR_MAP" ]; then
        INVENTORY_ARGS="$INVENTORY_ARGS --prior-map $PRIOR_MAP --strict"
    fi
    python3 "$PKG/scripts/generate_inventory.py" $INVENTORY_ARGS > "$BUILD/inventory-report.json"
    INVENTORY="$PAYLOAD/inventory/wifi1b.inventory.tsv"
fi

printf 'SCOURGE WiFi %s bundle (%s)\n' "$VERSION" "$PROFILE" > "$PAYLOAD/README.txt"
cat >> "$PAYLOAD/README.txt" <<'EOF'

This bundle is WIP/offline-validated only; it is not VM-validated and not
car-validated. Apply only on the owner's own parked vehicle.

The package identity is `wifi` (display WiFi, lineage scourge.wifi). It
installs only the adapter QML paths from docs/25 §3; it never rewrites the
shared HomeScreen QML. The legacy Wifi1b tree is the frozen adoption source.

Migration (Wifi1b only; old WiFi absent):
  - If old WiFi is present, STOP and preserve state. The historical
    packages/migrate tool is quarantined (docs/38 §3.1): do not build or run it.
  - The driver refuses old WiFi, verifies the Wifi1b inventory, snapshots,
    moves owner data, renames the account/unit and retires the legacy
    shared-QML patch.
  - Rollback restores Wifi1b, never old WiFi.
  - Marker: /rw_data/wifi/.scourge-wifi-package. Do not reuse an older
    migrate stick after this marker exists.

Ports are manifest/bundle-owned (see config/ports.json); the UI does not
hardcode them. SSH remains key-only for the `wifi` account (UID 0).
EOF
if [ "$TEST_PRIORS" = 1 ]; then
    printf '\nTEST-ONLY-PRIORS: this bundle was built with synthetic prior hashes.\n' >> "$PAYLOAD/README.txt"
fi
if [ "$UNSIGNED" = 1 ]; then
    printf '\nUNSIGNED: local test bundle; apply only with --allow-unsigned.\n' >> "$PAYLOAD/README.txt"
fi

if [ "$PROFILE" = migrate ]; then
    echo "== adoption catalog =="
    python3 "$PKG/scripts/generate_catalog.py" \
        --inventory "$PAYLOAD/inventory/wifi1b.inventory.tsv" \
        --out "$PAYLOAD/catalog/legacy_catalog.json" > "$BUILD/catalog-report.json"
    if [ ! -f "$PAYLOAD/catalog/legacy_catalog.json" ]; then
        echo "note: no A1 adoption catalog: the inventory does not pin a complete" >&2
        echo "      /rw_data/wifi1b set (exact sha256 + size + mode). /app QML and the" >&2
        echo "      unit drop-ins are A2 migrate and are never A1. See $BUILD/catalog-report.json." >&2
    fi
fi

echo "== manifest =="
MANIFEST_ARGS="--payload $PAYLOAD --out $OUT/manifest.json --profile $PROFILE --legacy-root $LEGACY"
[ -n "$PRIOR_MAP" ] && MANIFEST_ARGS="$MANIFEST_ARGS --prior-map $PRIOR_MAP"
[ -n "$LEGACY_INVENTORY" ] && MANIFEST_ARGS="$MANIFEST_ARGS --inventory $INVENTORY"
[ "$TEST_PRIORS" = 1 ] && MANIFEST_ARGS="$MANIFEST_ARGS --test-priors"
python3 "$PKG/scripts/generate_manifest.py" $MANIFEST_ARGS
python3 "$PKG/scripts/validate_manifest.py" "$OUT/manifest.json"

echo "== runtime identity =="
python3 "$PKG/scripts/check_runtime.py" "$PAYLOAD"

if [ "$UNSIGNED" != 1 ]; then
    echo "== sign =="
    openssl pkey -in "$SIGN_KEY" -pubout -out "$BUILD/public.pem" 2>/dev/null
    python3 "$PKG/scripts/sign_manifest.py" sign --manifest "$OUT/manifest.json" \
        --key "$SIGN_KEY" --key-id "$KEY_ID" --out "$OUT/manifest.sig" > "$BUILD/public.hex"
    python3 "$PKG/scripts/sign_manifest.py" verify --manifest "$OUT/manifest.json" \
        --key-id "$KEY_ID" --pub "$BUILD/public.pem" --sig "$OUT/manifest.sig"
fi

MANIFEST_SHA=$(sha256sum "$OUT/manifest.json" | cut -d' ' -f1)
DROPBEAR_SHA=$(sha256sum "$PAYLOAD/bin/dropbearmulti" | cut -d' ' -f1)
python3 - "$OUT" "$BUILD_ID" "$PROFILE" "$TEST_PRIORS" "$UNSIGNED" \
    "$MANIFEST_SHA" "$DROPBEAR_SHA" "$LICENSE" <<'PY'
import hashlib, json, sys
from pathlib import Path
out = Path(sys.argv[1])
payload = out / "payload"
files = {}
for path in sorted(payload.rglob("*")):
    if path.is_file():
        files[str(path.relative_to(payload))] = hashlib.sha256(path.read_bytes()).hexdigest()
version = json.loads((out / "manifest.json").read_text(encoding="utf-8"))["version"]
meta = {
    "id": "wifi",
    "version": version,
    "build_id": sys.argv[2],
    "profile": sys.argv[3],
    "test_only_priors": sys.argv[4] == "1",
    "unsigned": sys.argv[5] == "1",
    "manifest_sha256": sys.argv[6],
    "dropbear_sha256": sys.argv[7],
    "license_payload": bool(sys.argv[8]),
    "payload_sha256": files,
}
(out / "build.json").write_text(json.dumps(meta, indent=2, sort_keys=True) + "\n",
                                encoding="utf-8")
PY

(
    cd "$OUT"
    find . -type f ! -name SHA256SUMS ! -name manifest.sig -print0 | \
        LC_ALL=C sort -z | xargs -0 sha256sum > SHA256SUMS
)
echo "bundle: $OUT"
echo "manifest sha256: $MANIFEST_SHA"
echo "build id: $BUILD_ID"
