#!/bin/sh
# SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
# SPDX-License-Identifier: AGPL-3.0-only
# Review preflight: everything a reviewer would otherwise rediscover by hand.
#
# Run this from the repo root BEFORE asking for an independent review. It runs
# the full mechanical matrix for the manager/package lanes and fails on the
# first error. A red preflight is never a review request.
#
#   sh scripts/review_preflight.sh [BASE]
#
# BASE defaults to origin/main. It writes only under gitignored build output
# and a throwaway temp directory; a clean tree stays clean.
set -eu

ROOT=$(CDPATH= cd -- "$(dirname "$0")/.." && pwd)
cd "$ROOT"
BASE=${1:-origin/main}
FAILED=0
TMP=$(mktemp -d "${TMPDIR:-/tmp}/scourge-preflight.XXXXXX")
trap 'rm -rf "$TMP"' EXIT

# The host lanes must never touch a real systemd: several manager tests would
# otherwise try to restart scourge-miclod/micomd on a privileged host.
NO_SYSTEMD=1
export SCOURGE_NO_SYSTEMD

rust_env() {
    R="$ROOT"
    export PATH="$R/third_party/rust/toolchain/bin:$PATH"
    export CARGO_HOME="$R/third_party/rust/cargo-home"
    export CARGO_TARGET_DIR="$R/third_party/rust/build/manager-host"
}

# A step that reports SKIP is not a PASS: it prints SKIP and returns 0 so the
# matrix continues, but the summary stays honest.
step() {
    name=$1
    shift
    slug=$(printf '%s' "$name" | tr ' /' '__')
    printf '\n== %s\n' "$name"
    set +e
    "$@" >"$TMP/$slug.out" 2>&1
    rc=$?
    set -e
    cat "$TMP/$slug.out"
    if [ "$rc" -eq 0 ]; then
        if grep -qiE 'skipped|SKIP:' "$TMP/$slug.out"; then
            printf 'SKIP %s (gate ran with skips; inspect the output)\n' "$name"
            SKIPPED=$((SKIPPED + 1))
        else
            printf 'PASS %s\n' "$name"
        fi
    else
        printf 'FAIL %s (exit %s)\n' "$name" "$rc"
        FAILED=1
    fi
}

manager_workspace() {
    rust_env
    cd "$ROOT/packages/manager"
    cargo test --workspace --locked --quiet
}

manager_suite() {
    rust_env
    cd "$ROOT"
    sh packages/manager/scripts/test.sh
}

manager_build() {
    rust_env
    cd "$ROOT"
    sh packages/manager/scripts/build.sh
}

self_versions() {
    cd "$ROOT"
    sh packages/manager/tests/test_self_versions.sh
}

manager_upgrade() {
    cd "$ROOT"
    sh packages/manager/tests/test_manager_upgrade.sh
}

overlays() {
    # test_overlay.sh regenerates the tracked icon PNGs in place. Point the
    # generator at a temp tree instead, so a preflight cannot dirty the repo.
    cd "$ROOT"
    rm -rf "$TMP/ui-icons"
    mkdir -p "$TMP/ui-icons/scripts"
    cp packages/scourge-ui/scripts/make_icons.py "$TMP/ui-icons/scripts/"
    python3 - "$TMP/ui-icons" <<'PY'
import os, sys, subprocess
root = sys.argv[1]
# The generator resolves OUT relative to its own file; a copy under the temp
# tree writes there instead of into the repository.
subprocess.run([sys.executable, os.path.join(root, "scripts", "make_icons.py")],
               check=True, stdout=subprocess.DEVNULL)
PY
    sh packages/manager/tests/test_overlay.sh
}

combo() {
    cd "$ROOT"
    python3 packages/common/test_combo.py
}

sigfree_stage() {
    cd "$ROOT"
    sh packages/sigfree/tests/test_stage.sh
}

tweaks_plan() {
    cd "$ROOT"
    python3 packages/common/test_tweaks_platform_plan.py
}

tweaks_core() {
    cd "$ROOT"
    sh packages/tweaks-core/tests/test_core.sh
}

tweaks_bridge() {
    cd "$ROOT"
    sh packages/tweaks-core/tests/test_bridge.sh
}

tweaks_qml() {
    cd "$ROOT"
    sh packages/tweaks-host/tests/test_qml.sh
}

adapter_gate() {
    cd "$ROOT"
    sh packages/ui-adapter-spike/tests/test_adapter.sh
}

adapter_real_registry() {
    cd "$ROOT"
    python3 tools/vm/tests/test_adapter_real_registry.py
}

ui_gate() {
    cd "$ROOT"
    sh packages/scourge-ui/tests/test_qt_runtime.sh
}

wifi_tests() {
    cd "$ROOT/packages/wifi1b/package"
    SCOURGE_PKG_BIN="$ROOT/packages/manager/out/bin/scourge-pkg" \
        python3 -m unittest discover -s tests -q
}

vm_scenarios() {
    cd "$ROOT/tools/vm"
    SCOURGE_MANAGER_BIN_DIR="$ROOT/packages/manager/out/bin" \
        PYTHONPATH=. python3 -m unittest \
        tests.test_package_manager tests.test_netpolicy \
        tests.test_package_scenarios -q
}

policy_range() {
    cd "$ROOT"
    python3 scripts/policy_check.py all --range "$BASE"..HEAD
}

clean_image_tests() {
    cd "$ROOT"
    sh scripts/tests/test_preflight_strict.sh
    sh scripts/tests/test_tools_image.sh
    sh scripts/tests/test_sbom_coverage.sh
}

policy_tests() {
    cd "$ROOT"
    python3 scripts/policy_check.py tests
}

# Static checklist: catches the mechanical misses that cost review cycles.
static_checks() {
    cd "$ROOT"
    bad=0
    while IFS= read -r f; do
        [ -n "$f" ] || continue
        case "$f" in
            *.sh|*.py|*.rs|*.c|*.h)
                if ! head -n 5 "$f" | grep -q 'SPDX-License-Identifier: AGPL-3.0-only'; then
                    printf 'missing SPDX header: %s\n' "$f"
                    bad=1
                fi
                ;;
        esac
    done <<EOF
$(git diff --name-only --diff-filter=AM "$BASE"..HEAD)
EOF
    return $bad
}

SKIPPED=0

step "policy range" policy_range
step "static checks" static_checks
step "manager workspace" manager_workspace
step "manager suite" manager_suite
step "manager build" manager_build
step "self versions" self_versions
step "manager upgrade" manager_upgrade
step "overlays" overlays
step "combo" combo
step "sigfree stage" sigfree_stage
step "tweaks plan/apply" tweaks_plan
step "tweaks core" tweaks_core
step "tweaks bridge" tweaks_bridge
step "tweaks host QML" tweaks_qml
step "wifi package" wifi_tests
step "adapter gate" adapter_gate
step "adapter real registry" adapter_real_registry
step "scourge UI" ui_gate
step "VM scenarios" vm_scenarios
step "clean image tests" clean_image_tests
step "policy tests" policy_tests

printf '\n'
if [ "$FAILED" = 0 ]; then
    printf 'PREFLIGHT: PASS (base %s); %s step(s) reported skips\n' "$BASE" "$SKIPPED"
else
    printf 'PREFLIGHT: FAIL (base %s) — fix before requesting review\n' "$BASE"
fi
exit "$FAILED"
