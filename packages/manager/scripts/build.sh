#!/bin/sh
# SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
# SPDX-License-Identifier: AGPL-3.0-only
# Build the SCOURGE platform binaries for the head unit.
# Builder-only: the pinned Rust toolchain lives under gitignored third_party/.
# Usage: sh packages/manager/scripts/build.sh [--fetch]
set -eu

HERE=$(CDPATH= cd -- "$(dirname "$0")/.." && pwd)
ROOT=$(CDPATH= cd -- "$HERE/../.." && pwd)
TARGET=x86_64-unknown-linux-musl
TOOLCHAIN="${RUST_TOOLCHAIN_DIR:-$ROOT/third_party/rust/toolchain}"
CARGO="$TOOLCHAIN/bin/cargo"
RUSTC="$TOOLCHAIN/bin/rustc"
RUST_LLD="$TOOLCHAIN/lib/rustlib/x86_64-unknown-linux-gnu/bin/rust-lld"
VENDOR="$ROOT/third_party/rust/vendor/scourge-manager"
BUILD="$ROOT/third_party/rust/build/scourge-manager"
OUT="$HERE/out"
FETCH=0
if [ "$#" -gt 0 ]; then
    case "$1" in
        --fetch) FETCH=1 ;;
        *) OUT="$1" ;;
    esac
fi
[ -x "$CARGO" ] && [ -x "$RUSTC" ] && [ -x "$RUST_LLD" ] || {
    echo "ERROR: pinned Rust toolchain missing at $TOOLCHAIN" >&2
    echo "  Run: bash scripts/00_fetch_rust.sh" >&2
    exit 1
}

mkdir -p "$BUILD/cargo-home" "$OUT/bin" "$OUT/share" "$OUT/systemd"
if [ "$FETCH" = 1 ] || [ ! -d "$VENDOR" ]; then
    echo "== vendoring crates into $VENDOR"
    CARGO_HOME="$BUILD/fetch-home" "$CARGO" vendor --locked "$VENDOR" \
        --manifest-path "$HERE/Cargo.toml"
fi
cat > "$BUILD/cargo-home/config.toml" <<EOF
[build]
target = "$TARGET"

[target.$TARGET]
linker = "$RUST_LLD"

[source.crates-io]
replace-with = "vendored-sources"

[source.vendored-sources]
directory = "$VENDOR"
EOF

echo "== building SCOURGE platform $TARGET"
CARGO_HOME="$BUILD/cargo-home" CARGO_TARGET_DIR="$BUILD/target" RUSTC="$RUSTC" \
    "$CARGO" build --release --locked --offline --target "$TARGET" \
        --manifest-path "$HERE/Cargo.toml" \
        --config "target.$TARGET.linker=\"$RUST_LLD\""

BINS="scourged scourge-pkg scourge-launch scourge-micomd scourge-logd scourge-term"
for bin in $BINS; do
    src="$BUILD/target/$TARGET/release/$bin"
    [ -f "$src" ] || { echo "ERROR: missing $src" >&2; exit 1; }
    if readelf -l "$src" 2>/dev/null | grep -q 'INTERP'; then
        echo "ERROR: $bin is dynamically linked (PT_INTERP)" >&2; exit 1
    fi
    if readelf -d "$src" 2>/dev/null | grep -q 'NEEDED'; then
        echo "ERROR: $bin has shared-library dependencies" >&2; exit 1
    fi
    cp -f "$src" "$OUT/bin/$bin"
    chmod 0755 "$OUT/bin/$bin"
done

GATES="${SCOURGE_GATES_FILE:-$ROOT/config/update_gates.json}"
[ -f "$GATES" ] || { echo "ERROR: gates file missing: $GATES" >&2; exit 1; }
cp -f "$GATES" "$OUT/share/update_gates.json"
UNITS="scourged.service scourge-term.service scourge-micomd.service scourge-logd.service
scourge-recover.service scourge-manager-healthcheck.service scourge-manager-rollback.service"
for unit in $UNITS; do
    # `out/` survives between builds; a stale directory or symlink at the unit
    # path must not turn a rebuild into a hard failure.
    rm -rf "$OUT/systemd/$unit"
    cp -f "$HERE/release/systemd/$unit" "$OUT/systemd/"
done
# docs/28: the systemd >= 235 drop-in ships as an example (the vendor 225
# systemd fails to load an unknown lvalue) and the probe records whether it is
# safe to install on this unit.
mkdir -p "$OUT/share/netpolicy" "$OUT/scripts"
cp -f "$HERE/release/systemd/netpolicy.conf.example" "$OUT/share/netpolicy/"
cp -f "$HERE/scripts/netpolicy_probe.sh" "$OUT/scripts/netpolicy_probe.sh"
chmod 0755 "$OUT/scripts/netpolicy_probe.sh"
# The factory baseline: the image build writes manager.json once, outside the
# switch, so `scourge-launch` has a record to verify when no generation is
# selected. build_id is derived from the binary digests, never from a clock, so
# the same inputs give the same record. `commit` is build provenance, not a
# pin: set SCOURGE_BUILD_COMMIT to make the tree reproducible without git.
VERSION=$(sed -n 's/^version = "\(.*\)"/\1/p' "$HERE/Cargo.toml" | head -1)
[ -n "$VERSION" ] || { echo "ERROR: cannot read the workspace version" >&2; exit 1; }
COMMIT="${SCOURGE_BUILD_COMMIT:-}"
if [ -z "$COMMIT" ]; then
    COMMIT=$(git -C "$ROOT" rev-parse --short=12 HEAD 2>/dev/null || true)
fi
[ -n "$COMMIT" ] || COMMIT=unknown
BUILD_ID="build-$(for bin in $BINS; do
    printf '%s:%s\n' "$bin" "$(sha256sum "$OUT/bin/$bin" | cut -d' ' -f1)"
done | sha256sum | cut -c1-12)"
write_record() {
    # write_record DIR "BIN LIST" "UNIT LIST"
    dir=$1
    bins=$2
    units=$3
    {
        printf '{\n'
        printf '  "schema": 1,\n'
        printf '  "version": "%s",\n' "$VERSION"
        printf '  "commit": "%s",\n' "$COMMIT"
        printf '  "build_id": "%s",\n' "$BUILD_ID"
        printf '  "signature": "none",\n'
        printf '  "bins": {\n'
        first=1
        for bin in $bins; do
            [ "$first" = 1 ] && first=0 || printf ',\n'
            printf '    "%s": "%s"' "$bin" "$(sha256sum "$dir/bin/$bin" | cut -d' ' -f1)"
        done
        printf '\n  },\n'
        printf '  "units": [\n'
        first=1
        for unit in $units; do
            [ "$first" = 1 ] && first=0 || printf ',\n'
            printf '    "%s"' "$unit"
        done
        printf '\n  ]\n'
        printf '}\n'
    } > "$dir/manager.json"
    python3 -m json.tool "$dir/manager.json" >/dev/null
}
write_record "$OUT" "$BINS" "$UNITS"

# A candidate generation for `scourge-pkg self install`: the same binaries and
# units without the launcher, which stays factory-owned (a generation that
# pinned the selector would be able to change what runs it).
GEN="$OUT/generation"
GEN_BINS="scourged scourge-pkg scourge-logd scourge-micomd scourge-term"
rm -rf "$GEN"
mkdir -p "$GEN/bin" "$GEN/systemd" "$GEN/share"
for bin in $GEN_BINS; do
    cp -f "$OUT/bin/$bin" "$GEN/bin/$bin"
    chmod 0755 "$GEN/bin/$bin"
done
for unit in $UNITS; do
    rm -rf "$GEN/systemd/$unit"
    cp -f "$OUT/systemd/$unit" "$GEN/systemd/$unit"
done
cp -f "$OUT/share/update_gates.json" "$GEN/share/update_gates.json"
write_record "$GEN" "$GEN_BINS" "$UNITS"

# WS1a §1: the factory tree the recovery units exec. It is a complete copy of
# this build under /app/share/scourge/factory, so `scourge-recover.service`,
# `scourge-manager-healthcheck.service` and `scourge-manager-rollback.service`
# have a fixed, image-baked path to run that no generation and no selector can
# redirect. It carries its own record, verified by `factory_root()`.
FACTORY_OUT="$OUT/factory"
rm -rf "$FACTORY_OUT"
mkdir -p "$FACTORY_OUT/bin" "$FACTORY_OUT/systemd" "$FACTORY_OUT/share"
FACTORY_BINS="$BINS"
for bin in $FACTORY_BINS; do
    cp -f "$OUT/bin/$bin" "$FACTORY_OUT/bin/$bin"
    chmod 0755 "$FACTORY_OUT/bin/$bin"
done
for unit in $UNITS; do
    rm -rf "$FACTORY_OUT/systemd/$unit"
    cp -f "$OUT/systemd/$unit" "$FACTORY_OUT/systemd/$unit"
done
cp -f "$OUT/share/update_gates.json" "$FACTORY_OUT/share/update_gates.json"
write_record "$FACTORY_OUT" "$FACTORY_BINS" "$UNITS"

(
    cd "$OUT"
    find bin factory share systemd scripts -type f -print | LC_ALL=C sort | while IFS= read -r f; do
        sha256sum "$f"
    done > manifest.sha256
    sha256sum -c manifest.sha256 >/dev/null
)
echo "platform binaries built at: $OUT"
cat "$OUT/manifest.sha256"
