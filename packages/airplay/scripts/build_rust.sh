#!/bin/bash
# SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
# SPDX-License-Identifier: AGPL-3.0-only
# TARGET: Ioniq 5 Gen5W_L EU 260128.
# Build the static-musl AirPlay receiver with the pinned builder toolchain.
# Vendored crates stay under gitignored third_party/; the unit never sees Cargo.
set -euo pipefail
HERE="$(cd "$(dirname "$0")" && pwd)"
ROOT="$(cd "$HERE/.." && pwd)"
REPO="$(cd "$ROOT/../.." && pwd)"
CRATE="$ROOT/app"
OUT_DIR="$ROOT/build"

if [ -f "$REPO/config/paths.local.env" ]; then
    # shellcheck disable=SC1091
    . "$REPO/config/paths.local.env"
fi
THIRD_PARTY_DIR="${THIRD_PARTY_DIR:-third_party}"
case "$THIRD_PARTY_DIR" in
    /*) ;;
    *) THIRD_PARTY_DIR="$REPO/$THIRD_PARTY_DIR" ;;
esac
RUST_TOOLCHAIN_DIR="${RUST_TOOLCHAIN_DIR:-$THIRD_PARTY_DIR/rust/toolchain}"
case "$RUST_TOOLCHAIN_DIR" in
    /*) ;;
    *) RUST_TOOLCHAIN_DIR="$REPO/$RUST_TOOLCHAIN_DIR" ;;
esac
BUILD="$THIRD_PARTY_DIR/rust/build/airplay"
VENDOR="$THIRD_PARTY_DIR/rust/vendor/airplay"
TARGET=x86_64-unknown-linux-musl
CARGO="$RUST_TOOLCHAIN_DIR/bin/cargo"
RUSTC="$RUST_TOOLCHAIN_DIR/bin/rustc"
RUST_LLD="$RUST_TOOLCHAIN_DIR/lib/rustlib/x86_64-unknown-linux-gnu/bin/rust-lld"
FETCH=0

while [ "$#" -gt 0 ]; do
    case "$1" in
        --fetch) FETCH=1 ;;
        -h|--help)
            echo "usage: $0 [--fetch]"
            exit 0
            ;;
        *)
            echo "ERROR: unknown argument: $1" >&2
            exit 2
            ;;
    esac
    shift
done

[ -x "$CARGO" ] || {
    echo "ERROR: pinned Rust toolchain not found at $RUST_TOOLCHAIN_DIR" >&2
    echo "  Run: bash scripts/00_fetch_rust.sh" >&2
    exit 1
}
[ -x "$RUSTC" ] && [ -x "$RUST_LLD" ] || {
    echo "ERROR: Rust toolchain is incomplete" >&2
    exit 1
}
mkdir -p "$BUILD"
if [ "$FETCH" = 1 ]; then
    echo "== fetching crates into $VENDOR (network)"
    FETCH_HOME="$BUILD/fetch-cargo-home"
    mkdir -p "$FETCH_HOME"
    if [ ! -f "$CRATE/Cargo.lock" ]; then
        CARGO_HOME="$FETCH_HOME" RUSTC="$RUSTC" \
            "$CARGO" generate-lockfile --manifest-path "$CRATE/Cargo.toml"
        echo "   wrote app/Cargo.lock; commit it"
    fi
    CARGO_HOME="$FETCH_HOME" RUSTC="$RUSTC" \
        "$CARGO" vendor --locked "$VENDOR" --manifest-path "$CRATE/Cargo.toml"
elif [ ! -d "$VENDOR" ]; then
    echo "ERROR: no vendored crate cache at $VENDOR" >&2
    echo "  Run once with --fetch (network), then rebuild offline." >&2
    exit 1
fi

# The upstream advertisement derives RAOP `cn` from AudioCodec::ALL. This
# backend supports AAC-ELD mirror audio only; apply the pinned delta after
# every vendor so ALAC/audio-only AirPlay is never offered. The patch is
# idempotent: the marker string is part of the applied result.
PATCH="$ROOT/patches/0001-advertise-eld-only.patch"
VENDOR_CRATE="$VENDOR/rust-airplay"
[ -f "$PATCH" ] || { echo "ERROR: missing $PATCH" >&2; exit 1; }
[ -d "$VENDOR_CRATE" ] || { echo "ERROR: missing vendored $VENDOR_CRATE" >&2; exit 1; }
if ! grep -q 'SCOURGE: this backend decodes AAC-ELD' \
        "$VENDOR_CRATE/src/discovery/advertisement.rs"; then
    echo "== applying the ELD-only advertisement delta"
    patch -d "$VENDOR_CRATE" -p1 < "$PATCH"
fi

# Cargo verifies the checksum of every file in a vendored directory source.
# The pinned delta intentionally edits one vendored file, so refresh that
# entry after patching; otherwise a clean target fails before compiling.
python3 - "$VENDOR_CRATE" <<'PY'
import hashlib
import json
import sys
from pathlib import Path

root = Path(sys.argv[1])
patched = root / "src/discovery/advertisement.rs"
metadata = root / ".cargo-checksum.json"
data = json.loads(metadata.read_text(encoding="utf-8"))
data["files"]["src/discovery/advertisement.rs"] = hashlib.sha256(
    patched.read_bytes()).hexdigest()
metadata.write_text(json.dumps(data, separators=(",", ":")) + "\n",
                    encoding="utf-8")
PY

CARGO_HOME="$BUILD/cargo-home"
TARGET_DIR="$BUILD/target"
mkdir -p "$CARGO_HOME"
cat > "$CARGO_HOME/config.toml" <<EOF
[build]
target = "$TARGET"

[target.$TARGET]
linker = "$RUST_LLD"

[source.crates-io]
replace-with = "vendored-sources"

[source."git+https://github.com/rust-airplay/rust-airplay?rev=e14c9ddac9266d8d995eab57e88975e8790be6f3"]
git = "https://github.com/rust-airplay/rust-airplay"
rev = "e14c9ddac9266d8d995eab57e88975e8790be6f3"
replace-with = "vendored-sources"

[source.vendored-sources]
directory = "$VENDOR"
EOF

echo "== building scourge-airplay for $TARGET (offline)"
CARGO_HOME="$CARGO_HOME" CARGO_TARGET_DIR="$TARGET_DIR" RUSTC="$RUSTC" \
    "$CARGO" build --release --locked --offline --target "$TARGET" \
        --manifest-path "$CRATE/Cargo.toml" \
        --config "target.$TARGET.linker=\"$RUST_LLD\""

for name in airplay-receiver airplay-supervisor; do
    BIN="$TARGET_DIR/$TARGET/release/$name"
    [ -f "$BIN" ] || {
        echo "ERROR: cargo did not produce $BIN" >&2
        exit 1
    }
    if readelf -l "$BIN" 2>/dev/null | grep -q INTERP; then
        echo "ERROR: $name has a program interpreter (dynamic, not static)" >&2
        exit 1
    fi
    if readelf -d "$BIN" 2>/dev/null | grep -q NEEDED; then
        echo "ERROR: $name has dynamic library dependencies" >&2
        readelf -d "$BIN" >&2
        exit 1
    fi
    file "$BIN" | grep -q 'static' || {
        echo "ERROR: $name does not look static" >&2
        file "$BIN" >&2
        exit 1
    }
    mkdir -p "$OUT_DIR"
    cp -f "$BIN" "$OUT_DIR/$name"
    chmod 0755 "$OUT_DIR/$name"
    echo "wrote $OUT_DIR/$name ($(stat -c '%s' "$OUT_DIR/$name") bytes)"
    echo "sha256 $(sha256sum "$OUT_DIR/$name" | cut -d' ' -f1)"
done
