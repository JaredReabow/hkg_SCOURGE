#!/bin/sh
# SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
# SPDX-License-Identifier: AGPL-3.0-only
# Stage the platform overlay for a named image release.
#
#   TOCTOU V0.7      : scourged + scourge-pkg + scourge-term + SCOURGE UI
#   Unsigned V0.3    : scourge-micomd + scourge-logd (the unsigned normal-USB
#                      firmware package layered on a V0.7-class image)
#
# Usage: sh scripts/stage_overlay.sh toctou-v0.7 OUT_DIR
#        sh scripts/stage_overlay.sh unsigned-v0.3 OUT_DIR
# Env: SCOURGE_STOCK_QML  patch this stock Advanced QML for the V0.7 UI
#      SCOURGE_UI_OVERLAY prebuilt qml_eco3.0 overlay (alternative)
set -eu
HERE=$(CDPATH= cd -- "$(dirname "$0")/.." && pwd)
ROOT=$(CDPATH= cd -- "$HERE/../.." && pwd)
RELEASE="${1:?usage: stage_overlay.sh <toctou-v0.7|unsigned-v0.3> OUT_DIR}"
OUT="${2:?usage: stage_overlay.sh <release> OUT_DIR}"
BIN="$HERE/out/bin"
[ -d "$BIN" ] || { echo "build the manager first: sh packages/manager/scripts/build.sh" >&2; exit 1; }
mkdir -p "$OUT"
STAMP=1794317608

stage_units() {
    for unit in "$@"; do
        mkdir -p "$OUT/etc/systemd/system"
        cp -f "$HERE/release/systemd/$unit" "$OUT/etc/systemd/system/$unit"
        mkdir -p "$OUT/etc/systemd/system/multi-user.target.wants"
        ln -sfn "../$unit" "$OUT/etc/systemd/system/multi-user.target.wants/$unit"
    done
}

stage_factory_tree() {
    # WS1a §1: the image-baked factory tree the recovery units exec, at the
    # literal path in their ExecStart. It is copied whole from the build, so the
    # record it carries pins the exact bytes that land here and no generation,
    # selector or rollback can redirect it.
    [ -d "$HERE/out/factory/bin" ] || {
        echo "ERROR: the build has no factory tree: sh packages/manager/scripts/build.sh" >&2
        exit 1
    }
    mkdir -p "$OUT/app/share/scourge/factory"
    cp -R "$HERE/out/factory/." "$OUT/app/share/scourge/factory/"
    chmod 0755 "$OUT/app/share/scourge/factory/bin/"*
}

rewrite_tree_units() {
    # rewrite_tree_units DIR UNIT... — the nested factory tree is copied from
    # the complete build (all build units), but the image installs only the
    # release's unit set. The record must name the units the image fixes, or
    # the manager restarts units that do not exist.
    dir=$1
    shift
    python3 - "$dir/manager.json" "$@" <<'TREE_RECORD'
import json
import sys
path, *units = sys.argv[1:]
with open(path) as handle:
    document = json.load(handle)
document["units"] = units
with open(path, "w") as handle:
    json.dump(document, handle, indent=2)
    handle.write("\n")
TREE_RECORD
}

write_factory_record() {
    # write_factory_record "BIN LIST" "UNIT LIST" — pin exactly what this
    # overlay leaves in /app/share/scourge. scourge-launch verifies this record
    # before it execs a factory binary, so a missing or stale record is a
    # reported `pinned=false`, never silent trust. Pins are per-file, not a
    # claim of completeness: the two release overlays stage different binaries
    # into the same directory and either record verifies against the tree.
    share="$OUT/app/share/scourge"
    version=$(sed -n 's/^version = "\(.*\)"/\1/p' "$HERE/Cargo.toml" | head -1)
    [ -n "$version" ] || { echo "ERROR: cannot read the workspace version" >&2; exit 1; }
    commit="${SCOURGE_BUILD_COMMIT:-}"
    if [ -z "$commit" ]; then
        commit=$(git -C "$ROOT" rev-parse --short=12 HEAD 2>/dev/null || true)
    fi
    [ -n "$commit" ] || commit=unknown
    build_id="build-$(for bin in $1; do
        printf '%s:%s\n' "$bin" "$(sha256sum "$share/bin/$bin" | cut -d' ' -f1)"
    done | sha256sum | cut -c1-12)"
    {
        printf '{\n'
        printf '  "schema": 1,\n'
        printf '  "version": "%s",\n' "$version"
        printf '  "commit": "%s",\n' "$commit"
        printf '  "build_id": "%s",\n' "$build_id"
        printf '  "signature": "none",\n'
        printf '  "bins": {\n'
        first=1
        for bin in $1; do
            [ "$first" = 1 ] && first=0 || printf ',\n'
            printf '    "%s": "%s"' "$bin" "$(sha256sum "$share/bin/$bin" | cut -d' ' -f1)"
        done
        printf '\n  },\n'
        printf '  "units": [\n'
        first=1
        for unit in $2; do
            [ "$first" = 1 ] && first=0 || printf ',\n'
            printf '    "%s"' "$unit"
        done
        printf '\n  ]\n'
        printf '}\n'
    } > "$share/manager.json"
    python3 -m json.tool "$share/manager.json" >/dev/null
}

case "$RELEASE" in
toctou-v0.7)
    mkdir -p "$OUT/app/share/scourge/bin"
    # scourge-launch is the selector every fixed unit execs (WS1a §2); it is
    # release-agnostic and never itself selected.
    for bin in scourged scourge-pkg scourge-term scourge-launch; do
        cp -f "$BIN/$bin" "$OUT/app/share/scourge/bin/$bin"
        chmod 0755 "$OUT/app/share/scourge/bin/$bin"
    done
    cp -f "$HERE/out/share/update_gates.json" "$OUT/app/share/scourge/update_gates.json"
    # docs/28: the on-unit paths the policy doc names. The drop-in stays an
    # example because the vendor systemd 225 cannot load IPAddressAllow=.
    mkdir -p "$OUT/app/share/scourge/scripts" "$OUT/app/share/scourge/netpolicy"
    cp -f "$HERE/scripts/netpolicy_probe.sh" "$OUT/app/share/scourge/scripts/netpolicy_probe.sh"
    chmod 0755 "$OUT/app/share/scourge/scripts/netpolicy_probe.sh"
    cp -f "$HERE/release/systemd/netpolicy.conf.example" \
        "$OUT/app/share/scourge/netpolicy/netpolicy.conf.example"
    stage_factory_tree
    rewrite_tree_units "$OUT/app/share/scourge/factory" \
        scourged.service scourge-term.service \
        scourge-manager-healthcheck.service scourge-recover.service \
        scourge-manager-rollback.service
    stage_units scourged.service scourge-term.service scourge-manager-healthcheck.service
    # WS1a §1: the recovery and rollback units are factory-fixed files that run
    # the factory binary directly. They are installed, not enabled: the
    # rollback is started on demand by the healthcheck after a failed probe, and
    # recover still waits for its validated enable line, so no unit here gates
    # multi-user.target except the probe itself and nothing starts a service at
    # build time.
    for unit in scourge-recover.service scourge-manager-rollback.service; do
        mkdir -p "$OUT/etc/systemd/system"
        cp -f "$HERE/release/systemd/$unit" "$OUT/etc/systemd/system/$unit"
    done
    write_factory_record "scourged scourge-pkg scourge-term scourge-launch" \
        "scourged.service scourge-term.service scourge-manager-healthcheck.service scourge-recover.service scourge-manager-rollback.service"
    UI="${SCOURGE_UI_OVERLAY:-}"
    STOCK_TAR="${SCOURGE_STOCK_TAR:-$ROOT/work/stock-plain.tar.gz}"
    TMP_STOCK=""
    if [ -z "${SCOURGE_STOCK_QML:-}" ] && [ -z "$UI" ] && [ -f "$STOCK_TAR" ]; then
        TMP_STOCK=$(mktemp -d "${TMPDIR:-/tmp}/scourge-stockqml.XXXXXX")
        trap 'rm -rf "$TMP_STOCK"' EXIT
        tar -xOzf "$STOCK_TAR" \
            ./app/share/AppHomeScreen/qml_eco3.0/HomeScreen/QHMI_HomeScreenMain_Advanced.qml \
            > "$TMP_STOCK/QHMI_HomeScreenMain_Advanced.qml" || {
            echo "ERROR: cannot extract the stock Advanced QML from $STOCK_TAR" >&2
            exit 1
        }
        tar -xOzf "$STOCK_TAR" \
            ./app/share/AppHomeScreen/qml_eco3.0/HomeScreen/main.qml \
            > "$TMP_STOCK/main.qml" || {
            echo "ERROR: cannot extract the stock main.qml from $STOCK_TAR" >&2
            exit 1
        }
        SCOURGE_STOCK_QML="$TMP_STOCK/QHMI_HomeScreenMain_Advanced.qml"
    fi
    if [ -z "$UI" ] && [ -n "${SCOURGE_STOCK_QML:-}" ]; then
        UI="$HERE/out/ui-overlay"
        SCOURGE_STOCK_QML="$SCOURGE_STOCK_QML" \
            sh "$ROOT/packages/scourge-ui/scripts/build_overlay.sh" "$UI" >/dev/null
    fi
    [ -n "$UI" ] || {
        echo "ERROR: V0.7 needs SCOURGE_STOCK_QML or SCOURGE_UI_OVERLAY" >&2
        echo "  (the image build has the owner's stock QML; do not ship a guessed patch)" >&2
        exit 1
    }
    # UI is the qml_eco3.0 directory; its sibling scourge/ holds the icons.
    mkdir -p "$OUT/app/share/AppHomeScreen/qml_eco3.0" "$OUT/app/share/AppHomeScreen/scourge"
    cp -R "$UI/." "$OUT/app/share/AppHomeScreen/qml_eco3.0/"
    if [ -d "$(dirname "$UI")/scourge" ]; then
        cp -f "$(dirname "$UI")/scourge/"*.png "$OUT/app/share/AppHomeScreen/scourge/"
    elif [ -d "$ROOT/packages/scourge-ui/artifacts/assets/scourge" ]; then
        cp -f "$ROOT/packages/scourge-ui/artifacts/assets/scourge/"*.png \
            "$OUT/app/share/AppHomeScreen/scourge/"
    fi
    ;;
unsigned-v0.3)
    mkdir -p "$OUT/app/share/scourge/bin"
    for bin in scourge-micomd scourge-logd scourge-launch; do
        cp -f "$BIN/$bin" "$OUT/app/share/scourge/bin/$bin"
        chmod 0755 "$OUT/app/share/scourge/bin/$bin"
    done
    # The factory tree is release-agnostic: this overlay refreshes the same
    # image-baked copy, so the units' literal factory path exists on either
    # release and its record still pins the bytes.
    stage_factory_tree
    stage_units scourge-micomd.service scourge-logd.service
    cp -f "$HERE/release/micom.json.example" "$OUT/app/share/scourge/micom.json.example"
    write_factory_record "scourge-micomd scourge-logd scourge-launch" \
        "scourge-micomd.service scourge-logd.service"
    ;;
*)
    echo "unknown release: $RELEASE" >&2
    exit 2
    ;;
esac

find "$OUT" -exec touch -h -d "@$STAMP" {} +
echo "staged $RELEASE overlay at $OUT"
find "$OUT" \( -type f -o -type l \) -print | LC_ALL=C sort
