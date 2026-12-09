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

for bin in scourged scourge-pkg scourge-micomd scourge-logd scourge-term; do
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
cp -f "$HERE/release/systemd/scourged.service" "$OUT/systemd/"
cp -f "$HERE/release/systemd/scourge-term.service" "$OUT/systemd/"
cp -f "$HERE/release/systemd/scourge-micomd.service" "$OUT/systemd/"
cp -f "$HERE/release/systemd/scourge-logd.service" "$OUT/systemd/"
# docs/28: the systemd >= 235 drop-in ships as an example (the vendor 225
# systemd fails to load an unknown lvalue) and the probe records whether it is
# safe to install on this unit.
mkdir -p "$OUT/share/netpolicy" "$OUT/scripts"
cp -f "$HERE/release/systemd/netpolicy.conf.example" "$OUT/share/netpolicy/"
cp -f "$HERE/scripts/netpolicy_probe.sh" "$OUT/scripts/netpolicy_probe.sh"
chmod 0755 "$OUT/scripts/netpolicy_probe.sh"
(
    cd "$OUT"
    find bin share systemd scripts -type f -print | LC_ALL=C sort | while IFS= read -r f; do
        sha256sum "$f"
    done > manifest.sha256
    sha256sum -c manifest.sha256 >/dev/null
)
echo "platform binaries built at: $OUT"
cat "$OUT/manifest.sha256"
