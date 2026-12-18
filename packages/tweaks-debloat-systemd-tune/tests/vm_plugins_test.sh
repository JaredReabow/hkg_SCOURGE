#!/bin/sh
# SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
# SPDX-License-Identifier: AGPL-3.0-only
# TARGET: Ioniq 5 Gen5W_L, firmware NE_E.EUR.S5W_L.001.001.260128 (EU).
#
# Run the Mode V vendor-systemd 225 lab scenario tweaks-debloat-plugins for
# all seven tweaks-debloat-* plugins and tweaks-core. Usage:
#   sh packages/tweaks-debloat-systemd-tune/tests/vm_plugins_test.sh ROOTFS_IMG KERNEL_IMG [launch.py args...]
set -eu
if [ "$#" -lt 2 ]; then
    echo "usage: $0 ROOTFS_IMG KERNEL_IMG [launch.py args...]" >&2
    exit 2
fi
ROOTFS=$1
KERNEL=$2
shift 2
[ -f "$ROOTFS" ] || { echo "missing rootfs image: $ROOTFS" >&2; exit 1; }
[ -f "$KERNEL" ] || { echo "missing kernel image: $KERNEL" >&2; exit 1; }
HERE=$(CDPATH= cd -- "$(dirname -- "$0")" && pwd)
REPO=$(CDPATH= cd -- "$HERE/../../.." && pwd)
TMPROOT=${TMPDIR:-/tmp}
WORK=$(mktemp -d "$TMPROOT/debloat-plugins-payload.XXXXXX")
cleanup() { rm -rf "$WORK"; }
trap cleanup EXIT INT TERM
PAYLOAD="$WORK/payload"
PT="$PAYLOAD/tweaks-debloat-test"
ROOTSRC="$PT/rootfs"
mkdir -p "$ROOTSRC"
touch "$PT/marker"
cp "$HERE/vm_plugins_runner.sh" "$PT/runner.sh"
chmod 0755 "$PT/runner.sh"
(cd "$REPO" && SKIP_PERSIST=1 sh packages/tweaks-core/scripts/build_payload.sh >/dev/null)
for pkg in tweaks-debloat-preload tweaks-debloat-dlt-throttle \
           tweaks-debloat-home-qml tweaks-debloat-plugin-trim \
           tweaks-debloat-smack-cache tweaks-debloat-ui-gate \
           tweaks-debloat-systemd-tune; do
    (cd "$REPO" && sh "packages/$pkg/scripts/build_bundle.sh" >/dev/null)
done
python3 - "$REPO" "$ROOTSRC" <<'PYFIXTURE'
import hashlib, json, shutil, sys
from pathlib import Path
repo, root = Path(sys.argv[1]), Path(sys.argv[2])
# tweaks-core payload comes from its staged payload tree
core = repo / "packages" / "tweaks-core"
cmanifest = json.loads((core / "manifest.json").read_text())
for entry in cmanifest["files"]:
    source = core / "out/usb/payload" / entry["payload"]
    if not source.is_file():
        raise SystemExit(f"missing core payload {source}")
    data = source.read_bytes()
    if hashlib.sha256(data).hexdigest() != entry["sha256"] or len(data) != entry["size"]:
        raise SystemExit(f"core payload pin mismatch {entry['payload']}")
    dest = root / entry["destination"].lstrip("/")
    dest.parent.mkdir(parents=True, exist_ok=True)
    shutil.copyfile(source, dest)
    dest.chmod(entry["mode"])
for pkg in ("tweaks-debloat-preload", "tweaks-debloat-dlt-throttle",
            "tweaks-debloat-home-qml", "tweaks-debloat-plugin-trim",
            "tweaks-debloat-smack-cache", "tweaks-debloat-ui-gate",
            "tweaks-debloat-systemd-tune"):
    bundle = repo / "packages" / pkg / "out" / "bundle" / pkg
    manifest = json.loads((bundle / "manifest.json").read_text())
    for entry in manifest["files"]:
        source = bundle / "payload" / entry["payload"]
        if not source.is_file():
            raise SystemExit(f"missing payload {source}")
        data = source.read_bytes()
        if hashlib.sha256(data).hexdigest() != entry["sha256"] or len(data) != entry["size"]:
            raise SystemExit(f"payload pin mismatch {pkg}:{entry['payload']}")
        dest = root / entry["destination"].lstrip("/")
        dest.parent.mkdir(parents=True, exist_ok=True)
        shutil.copyfile(source, dest)
        dest.chmod(entry["mode"])
# Synthetic first-party fixture files (no OEM content).
def put(rel, text, mode=0o644):
    dest = root / rel.lstrip("/")
    dest.parent.mkdir(parents=True, exist_ok=True)
    dest.write_text(text)
    dest.chmod(mode)
put("rw_data/dlt/dlt.conf",
    "LoggingMode = 1\nContextLogLevel = 4\n"
    "ForceContextLogLevelAndTraceStatus = 0\n"
    "OtherKey = keep-this-line\n")
qml_main = """import QtQuick 2.0
Item {
    Flickable {
        displayMarginBeginning: homepage.width*(totalPagesNormalMode + 1)
        Loader {
//                asynchronous: AppHomeModel.currentHomeAdvancedPageIdx == index || index == 0 ? false : true;
        }
    }
    function goHistorypage() {
        homepage.positionViewAtIndex(2,ListView.Beginning)
    }
}
"""
put("rw_data/ioniqapp/qml/QHMI_HomeScreenMain_Advanced.qml", qml_main)
confirm = """import QtQuick 2.0
Timer { interval: 150 }
function f(ticks) {
    if (ticks === 10 || ticks === 16 || ticks === 22 || ticks === 30) {}
    if (ticks >= 34) {}
}
"""
put("rw_data/ioniqapp/qml/Screen_AppStandbyClock_Confirm.qml", confirm)
put("rw_data/ioniqapp/qml/Screen_AppStandbyClock_Confirm_Profile.qml", confirm)
put("etc/systemd/system/connman.service.d/60-foreign.conf",
    "# foreign package drop-in fixture\n", 0o644)
PYFIXTURE
cd "$REPO/tools/vm"
exec python3 -B launch.py run --profile conformance \
    --scenario tweaks-debloat-plugins \
    --rootfs "$ROOTFS" --kernel-image "$KERNEL" \
    --payload "$PAYLOAD" --timeout 420 "$@"
