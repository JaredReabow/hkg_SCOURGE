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
# It writes only under gitignored build output and a throwaway temp directory;
# a clean tree stays clean and no host service is touched.
set -eu

ROOT=$(CDPATH= cd -- "$(dirname "$0")/.." && pwd)
cd "$ROOT"
BASE=${1:-origin/main}
FAILED=0
SKIPPED=0
TMP=$(mktemp -d "${TMPDIR:-/tmp}/scourge-preflight.XXXXXX")
trap 'rm -rf "$TMP"' EXIT

# In-process tests deliberately unset SCOURGE_NO_SYSTEMD, and cargo runs tests
# concurrently, so an env export cannot keep the host safe. A stub systemctl on
# the seam is durable: every service call lands in the stub no matter which
# variable the test toggles.
FAKE_SYSTEMCTL="$TMP/systemctl"
cat >"$FAKE_SYSTEMCTL" <<'EOF'
#!/bin/sh
printf '%s\n' "$*" >>"${SCOURGE_PREFLIGHT_SYSTEMCTL_LOG:-/dev/null}"
case "$1" in
    is-enabled|is-active) exit 1 ;;
    *) exit 0 ;;
esac
EOF
chmod 755 "$FAKE_SYSTEMCTL"
# Also shadow the bare name on PATH: tests set and then remove the env seam,
# so only a PATH-level stub survives the race.
mkdir -p "$TMP/bin"
cp "$FAKE_SYSTEMCTL" "$TMP/bin/systemctl"
export PATH="$TMP/bin:$PATH"
export SCOURGE_SYSTEMCTL="$FAKE_SYSTEMCTL"
export SCOURGE_PREFLIGHT_SYSTEMCTL_LOG="$TMP/systemctl.log"
# Do not export SCOURGE_NO_SYSTEMD globally: the split-migration test asserts
# that verify() rejects a still-active legacy writer, which the var disables.
# The PATH stub already keeps real systemd out of reach.

rust_env() {
    R="$ROOT"
    export PATH="$R/third_party/rust/toolchain/bin:$PATH"
    export CARGO_HOME="$R/third_party/rust/cargo-home"
    export CARGO_TARGET_DIR="$R/third_party/rust/build/manager-host"
}

# A step that reports a real skip is not a PASS: it prints SKIP and returns 0
# so the matrix continues, but the summary stays honest. Only explicit skip
# counts are treated as skips (`skipped=N` with N>0), not the word inside
# "0 skipped".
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
        if grep -Eq 'skipped=[1-9]|^SKIP:' "$TMP/$slug.out"; then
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

manager_update() {
    cd "$ROOT"
    if [ -f packages/manager/tests/test_manager_update.sh ]; then
        sh packages/manager/tests/test_manager_update.sh
    else
        echo "SKIP: test_manager_update.sh not present"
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
    SCOURGE_PKG_BIN="$ROOT/packages/manager/out/bin/scourge-pkg" \
        python3 -m unittest discover -s tests -q
}

package_tests() {
    cd "$ROOT"
    python3 -m unittest discover -s packages/networking-ssh/tests -q
    python3 packages/netbridge/tests/test_daemon.py
    python3 packages/netbridge/tests/test_manifest.py
    python3 packages/netbridge/tests/test_manager_paths.py
    sh packages/netbridge/tests/test_page_qml.sh
    python3 -m unittest discover -s packages/net-tools/tests -q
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

policy_tests() {
    cd "$ROOT"
    python3 scripts/policy_check.py tests
}

clean_image_tests() {
    cd "$ROOT"
    sh scripts/tests/test_preflight_strict.sh
    sh scripts/tests/test_tools_image.sh
    sh scripts/tests/test_sbom_coverage.sh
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

step "policy range" policy_range
step "static checks" static_checks
step "manager workspace" manager_workspace
step "manager suite" manager_suite
step "manager build" manager_build
step "self versions" self_versions
step "manager upgrade" manager_upgrade
step "manager update" manager_update
step "overlays" overlays
step "combo" combo
step "sigfree stage" sigfree_stage
step "tweaks plan/apply" tweaks_plan
step "tweaks core" tweaks_core
step "tweaks bridge" tweaks_bridge
step "tweaks host QML" tweaks_qml
step "wifi package" wifi_tests
step "package tests" package_tests
step "adapter gate" adapter_gate
step "adapter real registry" adapter_real_registry
step "scourge UI" ui_gate
step "VM scenarios" vm_scenarios
step "policy tests" policy_tests
step "clean image tests" clean_image_tests

printf '\n'
if [ "$FAILED" = 0 ]; then
    printf 'PREFLIGHT: PASS (base %s); %s step(s) reported skips\n' "$BASE" "$SKIPPED"
else
    printf 'PREFLIGHT: FAIL (base %s) — fix before requesting review\n' "$BASE"
fi
exit "$FAILED"
