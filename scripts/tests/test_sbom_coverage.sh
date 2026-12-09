#!/bin/sh
# SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
# SPDX-License-Identifier: AGPL-3.0-only
# Test for scripts/21_sbom.py --check: every release-inventory artifact must
# be accounted for by an SBOM component or by an exemption with a reason. An
# artifact added to the inventory without an SBOM entry is a gap.
set -eu
HERE=$(CDPATH= cd -- "$(dirname "$0")" && pwd)
ROOT=$(CDPATH= cd -- "$HERE/../.." && pwd)
TMP=$(mktemp -d "${TMPDIR:-/tmp}/scourge-sbom.XXXXXX")
trap 'rm -rf "$TMP"' EXIT
OUT="$TMP/out"
fail() {
    echo "FAIL: $*" >&2
    exit 1
}

mkdir -p "$OUT/package_second/HU/images" "$OUT/package_wrapper"
printf 'stage1\n' > "$OUT/stage1.te2"
printf 'second\n' > "$OUT/package_second/BUILD.txt"
printf 'second rootfs\n' > "$OUT/package_second/HU/images/mango-rootfs.tar.gz"
printf 'wrapper\n' > "$OUT/package_wrapper/BUILD.txt"
printf 'usb image\n' > "$OUT/usb.img"
printf '[]\n' > "$OUT/regions.json"
python3 "$ROOT/scripts/build_release_inventory.py" --write --out-dir "$OUT" \
    >/dev/null

python3 "$ROOT/scripts/21_sbom.py" --check --inventory "$OUT/clean.json" \
    >"$TMP/log" 2>&1 || {
    cat "$TMP/log" >&2
    fail "SBOM rejected a fully covered inventory"
}
grep -F 'SBOM: OK' "$TMP/log" >/dev/null ||
    fail "SBOM check passed without the OK line"

# A file inside a shipped component tree is covered by that component: the
# SBOM classifies artifacts by component, it does not duplicate the inventory.
python3 - "$OUT/clean.json" <<'PY'
import hashlib
import json
import sys

path = sys.argv[1]
inventory = json.load(open(path))
data = b'wrapper payload\n'
inventory["artifacts"].append({
    "path": "package_wrapper/AppUpgrade",
    "sha256": hashlib.sha256(data).hexdigest(),
    "size": len(data),
})
json.dump(inventory, open(path, "w"), indent=2)
PY
python3 "$ROOT/scripts/21_sbom.py" --check --inventory "$OUT/clean.json" \
    >"$TMP/log" 2>&1 || {
    cat "$TMP/log" >&2
    fail "SBOM rejected a file inside a shipped component tree"
}

# Drift: a shipped artifact the SBOM does not know about.
python3 - "$OUT/clean.json" <<'PY'
import hashlib
import json
import sys

path = sys.argv[1]
inventory = json.load(open(path))
data = b'release notes\n'
inventory["artifacts"].append({
    "path": "release-notes.txt",
    "sha256": hashlib.sha256(data).hexdigest(),
    "size": len(data),
})
inventory["artifacts"].sort(key=lambda item: item["path"])
json.dump(inventory, open(path, "w"), indent=2)
PY
if python3 "$ROOT/scripts/21_sbom.py" --check --inventory "$OUT/clean.json" \
        >"$TMP/log" 2>&1; then
    fail "SBOM accepted an artifact it does not account for"
fi
grep -F 'release-notes.txt' "$TMP/log" >/dev/null || {
    cat "$TMP/log" >&2
    fail "SBOM gap did not name the artifact"
}

# A documented exemption closes the gap.
python3 - "$ROOT/release/clean.sbom.json" "$TMP/sbom.json" <<'PY'
import json
import sys

source, destination = sys.argv[1:3]
sbom = json.load(open(source))
sbom["exemptions"].append({
    "path": "release-notes.txt",
    "reason": "release notes, not software",
})
json.dump(sbom, open(destination, "w"), indent=2)
PY
python3 "$ROOT/scripts/21_sbom.py" --check --sbom "$TMP/sbom.json" \
    --inventory "$OUT/clean.json" >"$TMP/log" 2>&1 || {
    cat "$TMP/log" >&2
    fail "SBOM rejected a reasoned exemption"
}

# An exemption without a reason is not an exemption.
python3 - "$TMP/sbom.json" "$TMP/sbom-noreason.json" <<'PY'
import json
import sys

source, destination = sys.argv[1:3]
sbom = json.load(open(source))
sbom["exemptions"][-1].pop("reason")
json.dump(sbom, open(destination, "w"), indent=2)
PY
if python3 "$ROOT/scripts/21_sbom.py" --check --sbom "$TMP/sbom-noreason.json" \
        --inventory "$OUT/clean.json" >"$TMP/log" 2>&1; then
    fail "SBOM accepted an exemption without a reason"
fi
grep -F 'without a path and reason' "$TMP/log" >/dev/null || {
    cat "$TMP/log" >&2
    fail "reasonless exemption was not explained"
}

# A justified exemption is reported as a warning, not a gap, when the build
# did not produce that artifact (the unsigned lane has no USB image).
python3 - "$OUT/clean.json" <<'PY'
import json
import sys

path = sys.argv[1]
inventory = json.load(open(path))
inventory["artifacts"] = [
    item for item in inventory["artifacts"]
    if item["path"] not in ("regions.json", "release-notes.txt")
]
json.dump(inventory, open(path, "w"), indent=2)
PY
python3 "$ROOT/scripts/21_sbom.py" --check --inventory "$OUT/clean.json" \
    >"$TMP/log" 2>&1 || {
    cat "$TMP/log" >&2
    fail "SBOM rejected an inventory without an exempted artifact"
}
grep -F 'WARNING: exemption for regions.json' "$TMP/log" >/dev/null ||
    fail "missing exempted artifact did not warn"

echo "PASS: SBOM coverage fails on a gap and accepts reasoned exemptions"
