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
# BASE defaults to origin/main. The script is read-only except for build output
# under packages/manager/out and third_party/rust/build (both gitignored).
set -eu

ROOT=$(CDPATH= cd -- "$(dirname "$0")/.." && pwd)
cd "$ROOT"
BASE=${1:-origin/main}
FAILED=0

step() {
    name=$1
    shift
    printf '\n== %s\n' "$name"
    if "$@"; then
        printf 'PASS %s\n' "$name"
    else
        rc=$?
        printf 'FAIL %s (exit %s)\n' "$name" "$rc"
        FAILED=1
    fi
}

rust_env() {
    R="$ROOT"
    export PATH="$R/third_party/rust/toolchain/bin:$PATH"
    export CARGO_HOME="$R/third_party/rust/cargo-home"
    export CARGO_TARGET_DIR="$R/third_party/rust/build/manager-host"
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

manager_update() {
    cd "$ROOT"
    if [ -f packages/manager/tests/test_manager_update.sh ]; then
        sh packages/manager/tests/test_manager_update.sh
    else
        echo "not present yet; skipped"
    fi
}

overlays() {
    cd "$ROOT"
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
    # No tool should claim a PASS line it cannot back with a command.
    if git diff "$BASE"..HEAD -- tools/vm/toolsroot/scenarios.sh | grep -q '^+.*HARNESS_CHECK .* PASS'; then
        printf 'note: scenarios.sh adds PASS lines; run the case with real binaries\n'
    fi
    return $bad
}

step "policy range" policy_range
step "static checks" static_checks
step "manager workspace" manager_workspace
step "manager suite" manager_suite
step "manager build" manager_build
step "self versions" self_versions
step "manager update" manager_update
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
    printf 'PREFLIGHT: PASS (base %s)\n' "$BASE"
else
    printf 'PREFLIGHT: FAIL (base %s) — fix before requesting review\n' "$BASE"
fi
exit "$FAILED"
