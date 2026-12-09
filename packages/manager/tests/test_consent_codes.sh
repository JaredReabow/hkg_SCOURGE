#!/bin/sh
# SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
# SPDX-License-Identifier: AGPL-3.0-only
# CLI consent contract: a coded H1 is accepted by its stable code, the receipt
# and job record both code and ID, and --confirm-h1 is a boolean flag.
set -eu
HERE=$(CDPATH= cd -- "$(dirname "$0")/.." && pwd)
PKG=${1:-"$HERE/out/bin/scourge-pkg"}
[ -x "$PKG" ] || {
    echo "usage: sh tests/test_consent_codes.sh [scourge-pkg]" >&2
    exit 1
}
TMP=$(mktemp -d "${TMPDIR:-/tmp}/scourge-consent.XXXXXX")
trap 'rm -rf "$TMP"' EXIT
FS="$TMP/fs"
mkdir -p "$FS/etc"
printf 'consent-bytes\n' > "$TMP/new.conf"
python3 - "$TMP/bundle" "$TMP/gates.json" "$TMP/new.conf" <<'PY'
import hashlib, json, os, sys
bundle, gates, data = sys.argv[1], sys.argv[2], open(sys.argv[3], "rb").read()
os.makedirs(os.path.join(bundle, "payload"), exist_ok=True)
open(os.path.join(bundle, "payload", "new"), "wb").write(data)
manifest = {
  "schema": 1, "id": "consent-demo", "version": "1.0.0", "class": "app",
  "display_name": "Consent demo", "firmware": ["TEST"], "arch": ["x86_64"],
  "manager_min": "0.8.0",
  "payload": [{"path": "new", "sha256": hashlib.sha256(data).hexdigest(),
               "size": len(data)}],
  "files": [{"payload": "new", "destination": "/etc/consent-demo.conf",
             "sha256": hashlib.sha256(data).hexdigest(), "size": len(data),
             "mode": 420, "prior": {"kind": "absent"}}],
}
open(os.path.join(bundle, "manifest.json"), "w").write(json.dumps(manifest))
stock = b"0123456789ABCDEF"; patched = bytearray(stock); patched[4:7] = b"\x31\xc0\xc3"
g = {"schema": 1, "firmware": "TEST", "generated_by": "consent-test",
     "binary_order": ["launcher"], "limits":
     {"max_payload_file_bytes": 1024, "max_total_backup_bytes": 4096,
      "free_space_margin_bytes": 0},
     "binaries": [{"kind": "launcher", "label": "Test",
       "path": "/app/bin/AppLauncher", "size": len(stock),
       "stock_sha256": hashlib.sha256(stock).hexdigest(),
       "patched_sha256": hashlib.sha256(patched).hexdigest(),
       "stub_hex": "31c0c3",
       "patches": [{"name": "p", "offset": 4, "expect_hex": stock[4:7].hex()}]}],
     "smack_permissive": {"script": "/etc/smack_setup.sh",
       "flag": "/etc/smack_permissive", "flag_text": "flag\n",
       "stock_sha256": None, "provisioned": False,
       "replacements": [{"label": "x", "old": "old", "new": "new"}]}}
open(gates, "w").write(json.dumps(g))
PY
export SCOURGE_FS_ROOT="$FS" SCOURGE_GATES="$TMP/gates.json" SCOURGE_NO_SYSTEMD=1 SCOURGE_NO_REMOUNT=1

new_state() {
    ST="$TMP/state-$1"
    mkdir -p "$ST"
    printf '{"gear":"P","known":true,"age_ms":0}\n' > "$ST/vehicle.json"
}

plan_field() {
    # plan_field <python expression over the plan document>
    SCOURGE_ROOT="$ST" "$PKG" plan "$TMP/bundle" --allow-unsigned --json |
        python3 -c "import json,sys; d=json.load(sys.stdin); print($1)"
}

apply_out() {
    SCOURGE_ROOT="$ST" "$PKG" apply "$TMP/bundle" --approve \
        --allow-unsigned "$@" 2>&1
}

expect_refused() {
    # expect_refused <label> <expected text> [args...]
    label=$1; want=$2; shift 2
    set +e
    out=$(apply_out "$@")
    code=$?
    set -e
    if [ "$code" -eq 0 ]; then
        echo "FAIL: $label was accepted" >&2
        echo "$out" >&2
        exit 1
    fi
    case "$out" in
        *"$want"*) ;;
        *)
            echo "FAIL: $label did not say '$want'" >&2
            echo "$out" >&2
            exit 1
            ;;
    esac
    printf '%s\n' "$code"
}

new_state 1
PLAN=$(SCOURGE_ROOT="$ST" "$PKG" plan "$TMP/bundle" --allow-unsigned --json)
CODE=$(printf '%s' "$PLAN" | python3 -c 'import json,sys; d=json.load(sys.stdin); print([w["code"] for w in d["warnings"] if w.get("h1") and w.get("code")][0])')
ID=$(printf '%s' "$PLAN" | python3 -c 'import json,sys; d=json.load(sys.stdin); print([w["id"] for w in d["warnings"] if w.get("code")][0])')
[ "$CODE" = "bundle.unsigned" ] || { echo "FAIL: unexpected code $CODE" >&2; exit 1; }

RECEIPT=$(SCOURGE_ROOT="$ST" "$PKG" apply "$TMP/bundle" --approve \
    --allow-unsigned --accept-warning "$CODE" --confirm-h1 --json)
printf '%s' "$RECEIPT" | python3 -c '
import json, sys
receipt = json.load(sys.stdin)
assert receipt["status"] == "ok", receipt
assert receipt["trust"] == "unsigned", receipt
assert receipt["accepted_warnings"] == [{"code": "bundle.unsigned", "id": sys.argv[1]}], receipt
assert receipt["accepted_warning_ids"] == [sys.argv[1]], receipt
' "$ID"

STATUS=$(SCOURGE_ROOT="$ST" "$PKG" status consent-demo --json)
printf '%s' "$STATUS" | python3 -c '
import json, sys
doc = json.load(sys.stdin)
assert doc["installed"]["trust"] == "unsigned", doc
assert "trust" not in doc, doc
'
python3 -c '
import json, sys
receipt = json.load(open(sys.argv[1]))
assert receipt["trust"] == "unsigned", receipt
' "$ST/state/installed/consent-demo.json"
echo "PASS: code consent records both fields and installed.trust"

new_state 2
CODE=$(plan_field '[w["code"] for w in d["warnings"] if w.get("h1") and w.get("code")][0]')
# `true` reads like the boolean itself; it is still a value, not a bare flag.
for value in yes true; do
    code=$(expect_refused "confirm-h1 value" "--confirm-h1 takes no value" \
        --accept-warning "$CODE" --confirm-h1 "$value")
    [ "$code" = 64 ] || { echo "FAIL: --confirm-h1 $value exit $code, want 64" >&2; exit 1; }
done
echo "PASS: --confirm-h1 rejects a value with exit 64"

new_state 3
ID=$(printf '%s' "$(SCOURGE_ROOT="$ST" "$PKG" plan "$TMP/bundle" --allow-unsigned --json)" |
    python3 -c 'import json,sys; d=json.load(sys.stdin); print([w["id"] for w in d["warnings"] if w.get("code")][0])')
expect_refused "ID-only coded H1" "accept the code" --accept-warning "$ID" --confirm-h1 >/dev/null
echo "PASS: the generated ID of a coded H1 is not its consent"

new_state 4
expect_refused "confirmation alone" "must be accepted" --confirm-h1 >/dev/null
echo "PASS: --confirm-h1 alone is not consent"

new_state 5
expect_refused "unknown code" "unknown warning code" \
    --accept-warning catalog.unsigned --confirm-h1 >/dev/null
echo "PASS: an unknown stable code fails"

new_state 6
CODE=$(plan_field '[w["code"] for w in d["warnings"] if w.get("h1") and w.get("code")][0]')
expect_refused "duplicate code" "more than once" \
    --accept-warning "$CODE" --accept-warning "$CODE" --confirm-h1 >/dev/null
echo "PASS: a duplicate code fails"

new_state 7
CODE=$(plan_field '[w["code"] for w in d["warnings"] if w.get("h1") and w.get("code")][0]')
expect_refused "missing typed confirmation" "typed confirmation" \
    --accept-warning "$CODE" >/dev/null
echo "PASS: a coded H1 still needs the typed confirmation"

echo "ALL PASS: consent codes"
