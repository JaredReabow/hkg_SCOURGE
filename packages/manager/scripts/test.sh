#!/bin/sh
# SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
# SPDX-License-Identifier: AGPL-3.0-only
# Host-side test entry point. Uses the pinned toolchain, not a system cargo.
set -eu
HERE=$(CDPATH= cd -- "$(dirname "$0")/.." && pwd)
ROOT=$(CDPATH= cd -- "$HERE/../.." && pwd)
TOOLCHAIN="${RUST_TOOLCHAIN_DIR:-$ROOT/third_party/rust/toolchain}"
CARGO="$TOOLCHAIN/bin/cargo"
RUSTC="$TOOLCHAIN/bin/rustc"
[ -x "$CARGO" ] || { echo "ERROR: run scripts/00_fetch_rust.sh" >&2; exit 1; }
export PATH="$TOOLCHAIN/bin:$PATH"
export CARGO_HOME="$ROOT/third_party/rust/cargo-home"
export CARGO_TARGET_DIR="$ROOT/third_party/rust/build/manager-host"
cd "$HERE"
"$CARGO" test --workspace --locked "$@"
# The contract fixtures are shared with the Rust parser tests; this keeps the
# two shipped schemas honest even when only the filtered Rust subset ran.
python3 "$HERE/tests/test_contract_schema.py"
if [ "$#" -eq 0 ]; then
    sh tests/test_gates_parity.sh
    # The source client is a CLI surface, so it gets a real-binary test too.
    "$CARGO" build -p scourged --bins --locked >/dev/null
    sh tests/test_sources.sh "$CARGO_TARGET_DIR/debug/scourge-pkg"
    # The selector and the `self` lane are CLI surfaces, so they get a
    # real-binary test too (WS1a).
    sh tests/test_self_versions.sh "$CARGO_TARGET_DIR/debug/scourge-pkg" \
        "$CARGO_TARGET_DIR/debug/scourge-launch"
    # The fence, the journal and boot accounting are CLI surfaces too.
    sh tests/test_manager_upgrade.sh "$CARGO_TARGET_DIR/debug/scourge-pkg" \
        "$CARGO_TARGET_DIR/debug/scourge-launch"
    # The consent contract is a CLI surface: stable codes, paired audit and
    # the boolean H1 confirmation.
    sh tests/test_consent_codes.sh "$CARGO_TARGET_DIR/debug/scourge-pkg"
    # A2 `migrate` is a CLI surface too: the catalog digest gate, the dry-run
    # document, per-warning consent and the committed receipt.
    sh tests/test_migrate_cli.sh "$CARGO_TARGET_DIR/debug/scourge-pkg"
    # The audit trail and the support bundle are CLI surfaces too (WS5).
    sh tests/test_ops.sh "$CARGO_TARGET_DIR/debug/scourge-pkg"
    sh tests/test_support_bundle.sh "$CARGO_TARGET_DIR/debug/scourge-pkg"
    # The systemd half: the boot probe, the rollback unit and the 225 limits.
    sh tests/test_manager_update.sh "$CARGO_TARGET_DIR/debug/scourge-pkg" \
        "$CARGO_TARGET_DIR/debug/scourge-launch"
fi
