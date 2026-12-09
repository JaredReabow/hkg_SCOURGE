#!/bin/sh
# SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
# SPDX-License-Identifier: AGPL-3.0-only
# CLI surface for A2 `migrate` and its ordered inverse: the catalog digest gate,
# the dry-run documents, per-warning consent, the committed migration receipt and
# marker, and the removal that restores the legacy install in one plan.
set -eu
HERE=$(CDPATH= cd -- "$(dirname "$0")/.." && pwd)
PKG=${1:-"$HERE/out/bin/scourge-pkg"}
[ -x "$PKG" ] || {
    echo "usage: sh tests/test_migrate_cli.sh [scourge-pkg]" >&2
    exit 1
}
TMP=$(mktemp -d "${TMPDIR:-/tmp}/scourge-migrate-cli.XXXXXX")
trap 'rm -rf "$TMP"' EXIT
FS="$TMP/fs"
STATE="$TMP/state"
mkdir -p "$FS" "$STATE"

# The fixture: a patched host QML, its restore copy, the legacy daemon and unit,
# a schema-2 catalog and a schema-2 bundle. Everything is built locally.
python3 - "$TMP" "$FS" <<'PY'
import hashlib, json, os, sys

tmp, fs = sys.argv[1], sys.argv[2]


def write(path, data, mode):
    host = os.path.join(fs, path.lstrip("/"))
    os.makedirs(os.path.dirname(host), exist_ok=True)
    with open(host, "wb") as handle:
        handle.write(data)
    os.chmod(host, mode)
    return hashlib.sha256(data).hexdigest()


def sha(data):
    return hashlib.sha256(data).hexdigest()


HOST_QML = "/app/share/AppHomeScreen/qml_eco3.0/HomeScreen/QHMI_HomeScreenMain_Advanced.qml"
RESTORE = "/rw_data/battery/backup/latest/Advanced.qml"
LEGACY_DAEMON = "/rw_data/battery/battery_daemon"
LEGACY_UNIT = "/etc/systemd/system/battery-daemon.service"

patched = b"patched-advanced-qml\n"
restored = b"restored-advanced-qml\n"
daemon = b"legacy-daemon"
unit = b"legacy-unit\n"

write(HOST_QML, patched, 0o644)
write(RESTORE, restored, 0o644)
write(LEGACY_DAEMON, daemon, 0o755)
unit_hash = write(LEGACY_UNIT, unit, 0o644)

catalog = {
    "schema": 2,
    "packages": [{
        "legacy_id": "battery.legacy",
        "package": "battery",
        "lineage": "scourge.legacy.battery",
        "display_name": "Battery (legacy installer)",
        "inventory_path": "/rw_data/battery",
        "service": "battery-daemon.service",
        "service_probe": {"port": 46999},
        "sets": [{
            "set_id": "s2-b16a",
            "set_source": "owner-asset:" + "a" * 64,
            "capture_status": "captured",
            "files": [{
                "path": LEGACY_DAEMON,
                "sha256": sha(daemon),
                "size": len(daemon),
                "mode": 0o755,
            }],
            "external_files": [{
                "path": LEGACY_UNIT,
                "sha256": unit_hash,
                "size": len(unit),
                "mode": 0o644,
            }],
            "owner_links": [],
            "owner_data": ["/rw_data/battery"],
            "accounts": [],
        }],
        "host_variants": [{
            "patched_sha256": sha(patched),
            "restore_sha256": sha(restored),
            "restore_source": RESTORE,
            "size": len(restored),
            "mode": 0o644,
        }],
        "restore_source": "/rw_data/battery/backup/latest",
        "migration": {},
        "provides": [],
    }],
}
catalog_bytes = json.dumps(catalog, indent=2).encode()
catalog_path = os.path.join(tmp, "legacy_catalog.json")
with open(catalog_path, "wb") as handle:
    handle.write(catalog_bytes)
with open(os.path.join(tmp, "catalog.sha256"), "w") as handle:
    handle.write(sha(catalog_bytes) + "\n")

new = b"managed-daemon\n"
new_unit = b"managed-unit\n"
bundle = os.path.join(tmp, "bundle")
os.makedirs(os.path.join(bundle, "payload"), exist_ok=True)
payload = []
specs = []
for index, (data, destination, mode, prior) in enumerate([
    (new, "/app/share/scourge/packages/battery/f", 0o755, {"kind": "absent"}),
    (new_unit, LEGACY_UNIT, 0o644, {"kind": "sha256", "value": unit_hash}),
]):
    name = f"p{index}"
    with open(os.path.join(bundle, "payload", name), "wb") as handle:
        handle.write(data)
    payload.append({"path": name, "sha256": sha(data), "size": len(data)})
    specs.append({
        "payload": name,
        "destination": destination,
        "sha256": sha(data),
        "size": len(data),
        "mode": mode,
        "prior": prior,
    })
manifest = {
    "schema": 2,
    "id": "battery",
    "version": "1.0.0",
    "lineage": "scourge.battery",
    "display_name": "Battery",
    "class": "app",
    "scope": "package",
    "firmware": ["TEST"],
    "arch": ["x86_64"],
    "manager_min": "0.8.0",
    "removable": True,
    "requires_reboot": False,
    "payload": payload,
    "files": specs,
    "services": [{"unit": "battery-daemon.service", "enable": True, "start": "try"}],
    "data": [{"path": "/rw_data/battery", "purge_on_remove": False}],
}
with open(os.path.join(bundle, "manifest.json"), "w") as handle:
    json.dump(manifest, handle)

stock = b"0123456789ABCDEF"
patched_bin = bytearray(stock)
patched_bin[4:7] = b"\x31\xc0\xc3"
gates = {
    "schema": 1,
    "firmware": "TEST",
    "generated_by": "migrate-cli-test",
    "binary_order": ["launcher"],
    "limits": {
        "max_payload_file_bytes": 65536,
        "max_total_backup_bytes": 1 << 22,
        "free_space_margin_bytes": 0,
    },
    "binaries": [{
        "kind": "launcher",
        "label": "Test",
        "path": "/app/bin/AppLauncher",
        "size": len(stock),
        "stock_sha256": sha(stock),
        "patched_sha256": sha(bytes(patched_bin)),
        "stub_hex": "31c0c3",
        "patches": [{"name": "p", "offset": 4, "expect_hex": stock[4:7].hex()}],
    }],
    "smack_permissive": {
        "script": "/etc/smack_setup.sh",
        "flag": "/etc/smack_permissive",
        "flag_text": "flag\n",
        "stock_sha256": None,
        "provisioned": False,
        "replacements": [{"label": "x", "old": "old", "new": "new"}],
    },
}
with open(os.path.join(tmp, "gates.json"), "w") as handle:
    json.dump(gates, handle)
PY

DIGEST=$(cat "$TMP/catalog.sha256")
export SCOURGE_ROOT="$STATE" SCOURGE_FS_ROOT="$FS" SCOURGE_GATES="$TMP/gates.json"
export SCOURGE_NO_SYSTEMD=1 SCOURGE_NO_REMOUNT=1
printf '{"gear":"P","known":true,"age_ms":0}\n' > "$STATE/vehicle.json"

migrate_json() {
    # migrate_json [extra args...]: the document on stdout only.
    "$PKG" migrate --legacy battery.legacy --bundle "$TMP/bundle" \
        --catalog "$TMP/legacy_catalog.json" --catalog-sha256 "$DIGEST" \
        --allow-unsigned "$@"
}

migrate_out() {
    # migrate_out [extra args...]: stdout and the diagnostic on one stream.
    migrate_json "$@" 2>&1
}

expect_refused() {
    # expect_refused <label> <expected text> [extra args...]
    label=$1
    want=$2
    shift 2
    set +e
    out=$(migrate_out "$@")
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
}

marker="$FS/rw_data/battery/.scourge-battery-package"
[ ! -e "$marker" ] || { echo "FAIL: fixture already has a marker" >&2; exit 1; }

# 1. The dry run is the consent document: warnings, fingerprint, set id,
#    catalog hash and the resolved variant, and it writes nothing.
PLAN=$(migrate_json --json)
printf '%s' "$PLAN" | python3 -c '
import json, sys
doc = json.load(sys.stdin)
codes = [w["code"] for w in doc["warnings"] if w.get("code")]
# This bundle installs no tile, so `migration.package-ui` is not part of its
# plan; the Rust suite covers the tile-bearing case.
for code in ["bundle.unsigned", "catalog.unsigned", "migration.host-qml-restore",
             "migration.legacy-service-stop", "migration.legacy-files-retire",
             "migration.owner-data-snapshot", "migration.multi-step"]:
    assert code in codes, (code, codes)
assert doc["status"] == "planned", doc
assert doc["set_id"] == "s2-b16a", doc
assert doc["catalog_sha256"] == sys.argv[1], doc
assert len(doc["consent_fp"]) == 64, doc
assert doc["variant"]["path"].endswith("QHMI_HomeScreenMain_Advanced.qml"), doc
assert doc["variant"]["restore_sha256"] != doc["variant"]["patched_sha256"], doc
' "$DIGEST"
[ ! -e "$marker" ] || { echo "FAIL: the dry run wrote the marker" >&2; exit 1; }
[ ! -e "$STATE/state/installed/battery.json" ] ||
    { echo "FAIL: the dry run wrote a receipt" >&2; exit 1; }
echo "PASS: migrate dry run reports the consent document and writes nothing"

# 2. A changed catalog hash fails closed, with no writes.
expect_refused "changed catalog digest" "not the approved" \
    --catalog-sha256 "$(printf 'b%.0s' $(seq 64))" >/dev/null
[ ! -e "$marker" ] || { echo "FAIL: a bad digest wrote the marker" >&2; exit 1; }
echo "PASS: a changed catalog digest is refused"

# 3. Every hard warning is accepted separately. The fingerprint is supplied
#    here so the missing acceptance is the refusal under test.
FP=$(printf '%s' "$PLAN" | python3 -c '
import json, sys
print(json.load(sys.stdin)["consent_fp"])
')
CODE=$(printf '%s' "$PLAN" | python3 -c '
import json, sys
doc = json.load(sys.stdin)
print([w["code"] for w in doc["warnings"] if w["severity"] == "hard" and w.get("code")][0])
')
expect_refused "missing consent code" "must be accepted" \
    --approve --confirm-h1 --consent-fp "$FP" >/dev/null
echo "PASS: an unaccepted hard warning blocks the migration"

# 4. A stale --consent-fp is refused, and so is a missing one: the CLI is bound
#    to the dry run it printed, exactly like POST /migrate.
expect_refused "stale consent fingerprint" "stale plan" \
    --approve --confirm-h1 --consent-fp "$(printf 'c%.0s' $(seq 64))" \
    $(printf '%s' "$PLAN" | python3 -c '
import json, sys
doc = json.load(sys.stdin)
print(" ".join("--accept-warning " + v for v in doc["accept_required"]))
') >/dev/null
[ ! -e "$marker" ] || { echo "FAIL: a stale plan wrote the marker" >&2; exit 1; }
expect_refused "missing consent fingerprint" "stale plan" \
    --approve --confirm-h1 \
    $(printf '%s' "$PLAN" | python3 -c '
import json, sys
doc = json.load(sys.stdin)
print(" ".join("--accept-warning " + v for v in doc["accept_required"]))
') >/dev/null
[ ! -e "$marker" ] || { echo "FAIL: a missing fingerprint wrote the marker" >&2; exit 1; }
echo "PASS: a stale or missing consent fingerprint is refused with no writes"

# 5. The approved migration commits, records the migration and writes the
#    marker. The approved output is one JSON document: the receipt, never the
#    dry-run view followed by the receipt.
set -- --approve --confirm-h1 --consent-fp "$FP"
for value in $(printf '%s' "$PLAN" | python3 -c '
import json, sys
print(" ".join(json.load(sys.stdin)["accept_required"]))
'); do
    set -- "$@" --accept-warning "$value"
done
if ! "$PKG" migrate --legacy battery.legacy --bundle "$TMP/bundle" \
    --catalog "$TMP/legacy_catalog.json" --catalog-sha256 "$DIGEST" \
    --allow-unsigned --json "$@" >"$TMP/commit.json" 2>"$TMP/commit.err"; then
    cat "$TMP/commit.err" >&2
    exit 1
fi
python3 - "$TMP/commit.json" <<'PY'
import json, sys

# `json.load` rejects a second document, so an approved `--json` run that also
# printed the dry-run view fails here.
with open(sys.argv[1]) as handle:
    receipt = json.load(handle)
assert receipt["status"] == "ok", receipt
assert receipt["action"] == "apply", receipt
assert receipt["package"] == "battery", receipt
assert receipt["transaction"], receipt
PY
[ -e "$marker" ] || { echo "FAIL: the marker was not written" >&2; exit 1; }
[ ! -e "$FS/rw_data/battery/battery_daemon" ] ||
    { echo "FAIL: the legacy daemon was not retired" >&2; exit 1; }
grep -q "managed-unit" "$FS/etc/systemd/system/battery-daemon.service" ||
    { echo "FAIL: the package unit was not installed" >&2; exit 1; }
grep -q "restored-advanced-qml" \
    "$FS/app/share/AppHomeScreen/qml_eco3.0/HomeScreen/QHMI_HomeScreenMain_Advanced.qml" ||
    { echo "FAIL: the host variant was not restored" >&2; exit 1; }
python3 - "$STATE/state/installed/battery.json" "$DIGEST" <<'PY'
import json, sys

receipt = json.load(open(sys.argv[1]))
migration = receipt["migration"]
assert migration["id"] == "battery", migration
assert migration["legacy_id"] == "battery.legacy", migration
assert migration["set_id"] == "s2-b16a", migration
assert migration["catalog_sha256"] == sys.argv[2], migration
assert migration["snapshot"], migration
assert migration["host_qml"][0]["restore_source"].endswith("Advanced.qml"), migration
assert len(receipt["replaced_receipts"]) == 1, receipt
legacy = receipt["replaced_receipts"][0]
assert legacy["id"] == "battery.legacy", legacy
assert legacy["provenance"] == "legacy-adopted", legacy
assert legacy["version"] == "s2-b16a", legacy
assert legacy["adoption_backup"] == migration["snapshot"], legacy
PY
echo "PASS: the approved migration records the receipt, the snapshot and the marker"

# 6. The same legacy install is never migrated twice.
expect_refused "second migration" "already has a receipt" --json >/dev/null
echo "PASS: a second migration of the same legacy install is refused"

# 7. Removing a migrated package is the ordered inverse, and it is refused
#    without the owner's consent tokens: the migrated receipt, the snapshot, the
#    marker and every file stay exactly as the migration committed them.
tree_of() {
    (cd "$FS" && find . -path ./rw_data/scourge -prune -o -type f -print |
        LC_ALL=C sort | xargs -r sha256sum)
}
BEFORE=$(tree_of)
expect_remove_refused() {
    # expect_remove_refused <label> <expected text> [extra args...]
    label=$1
    want=$2
    shift 2
    set +e
    out=$("$PKG" remove battery "$@" 2>&1)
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
    [ -e "$STATE/state/installed/battery.json" ] ||
        { echo "FAIL: $label dropped the migrated receipt" >&2; exit 1; }
    [ -e "$marker" ] || { echo "FAIL: $label dropped the marker" >&2; exit 1; }
    [ -f "$FS/app/share/scourge/packages/battery/f" ] ||
        { echo "FAIL: $label removed a package file" >&2; exit 1; }
    [ "$(tree_of)" = "$BEFORE" ] ||
        { echo "FAIL: $label wrote to the tree" >&2; exit 1; }
}

# The receipt's recorded trust decision is `unsigned`, so the owner has to say
# so before a plan exists at all.
expect_remove_refused "a missing --allow-unsigned" "--allow-unsigned" --approve

# The dry run is the consent document: the migration id, the snapshot hash, the
# stable remove codes and the fingerprint. It writes nothing.
REMOVE_PLAN=$("$PKG" remove battery --json --allow-unsigned 2>/dev/null)
printf '%s' "$REMOVE_PLAN" | python3 -c '
import hashlib, json, sys
doc = json.load(sys.stdin)
codes = [w["code"] for w in doc["warnings"] if w.get("code")]
for code in ["remove.unsigned-bundle", "remove.migration-inverse",
             "remove.host-qml-restore", "remove.legacy-service-restore",
             "remove.receipt-restore", "remove.marker-remove",
             "remove.owner-data-preserve"]:
    assert code in codes, (code, codes)
assert doc["status"] == "planned", doc
assert doc["package"] == "battery", doc
assert doc["migration_id"] == "battery", doc
assert doc["legacy_id"] == "battery.legacy", doc
assert doc["set_id"] == "s2-b16a", doc
assert len(doc["snapshot_sha256"]) == 64, doc
assert len(doc["consent_fp"]) == 64, doc
assert doc["receipt"] == "battery.legacy", doc
assert doc["marker"].endswith("/.scourge-battery-package"), doc
assert doc["remove"], doc
assert doc["restore"], doc
# The restored legacy unit is shown with the bytes, size and mode the snapshot
# entry recorded, so the owner approves what step 4 writes.
unit = doc["unit"]
assert unit["path"] == "/etc/systemd/system/battery-daemon.service", unit
assert unit["sha256"] == hashlib.sha256(b"legacy-unit\n").hexdigest(), unit
assert unit["size"] == len(b"legacy-unit\n"), unit
assert unit["mode"] == 0o644, unit
assert unit["copy"].startswith(doc["snapshot"] + "/"), unit
# The captured state of the units the replacement retired, replayed after the
# legacy unit: a single legacy install replaces nothing else, so the list is
# present and empty.
assert doc["service_states"] == [], doc["service_states"]
'
[ "$(tree_of)" = "$BEFORE" ] || { echo "FAIL: the dry run wrote to the tree" >&2; exit 1; }
echo "PASS: the inverse dry run reports the consent document and writes nothing"

# A missing code, a missing fingerprint and a stale fingerprint are refused
# with no writes. The fingerprint is required: the CLI never falls back to a
# freshly rebuilt plan's value, so a registry bump between the dry run and the
# approval cannot be accepted silently.
REMOVE_FP=$(printf '%s' "$REMOVE_PLAN" | python3 -c '
import json, sys
print(json.load(sys.stdin)["consent_fp"])
')
expect_remove_refused "a missing consent code" "must be accepted" \
    --approve --allow-unsigned --confirm-h1 --consent-fp "$REMOVE_FP"
expect_remove_refused "a missing consent fingerprint" "stale plan" \
    --approve --allow-unsigned --confirm-h1 \
    $(printf '%s' "$REMOVE_PLAN" | python3 -c '
import json, sys
doc = json.load(sys.stdin)
print(" ".join("--accept-warning " + v for v in doc["accept_required"]))
')
expect_remove_refused "a stale consent fingerprint" "stale plan" \
    --approve --allow-unsigned --confirm-h1 --consent-fp "$(printf 'c%.0s' $(seq 64))" \
    $(printf '%s' "$REMOVE_PLAN" | python3 -c '
import json, sys
doc = json.load(sys.stdin)
print(" ".join("--accept-warning " + v for v in doc["accept_required"]))
')
echo "PASS: an unaccepted hard warning and a missing or stale fingerprint are refused"

# The approved inverse restores the legacy install: the unit, the daemon, the
# patched host QML, the legacy receipt and no marker. Owner data is only listed,
# never deleted, so a sentinel file inside the data directory must survive.
OWNER_SENTINEL="$FS/rw_data/battery/state/owner.json"
mkdir -p "$(dirname "$OWNER_SENTINEL")"
printf 'owner\n' > "$OWNER_SENTINEL"
set -- --approve --allow-unsigned --confirm-h1 --consent-fp "$REMOVE_FP"
for value in $(printf '%s' "$REMOVE_PLAN" | python3 -c '
import json, sys
print(" ".join(json.load(sys.stdin)["accept_required"]))
'); do
    set -- "$@" --accept-warning "$value"
done
if ! "$PKG" remove battery --json "$@" >"$TMP/remove.json" 2>"$TMP/remove.err"; then
    cat "$TMP/remove.err" >&2
    exit 1
fi
python3 - "$TMP/remove.json" <<'PY'
import json, sys

# `json.load` rejects a second document, so an approved `--json` run that also
# printed the dry-run view fails here.
with open(sys.argv[1]) as handle:
    receipt = json.load(handle)
assert receipt["status"] == "ok", receipt
assert receipt["action"] == "remove", receipt
assert receipt["package"] == "battery", receipt
assert receipt["transaction"], receipt
PY
[ ! -e "$marker" ] || { echo "FAIL: the marker survived the inverse" >&2; exit 1; }
[ ! -e "$STATE/state/installed/battery.json" ] ||
    { echo "FAIL: the migrated receipt survived the inverse" >&2; exit 1; }
[ -e "$STATE/state/installed/battery.legacy.json" ] ||
    { echo "FAIL: the legacy receipt was not restored" >&2; exit 1; }
[ "$(cat "$FS/etc/systemd/system/battery-daemon.service")" = "legacy-unit" ] ||
    { echo "FAIL: the legacy unit was not restored (found: $(cat "$FS/etc/systemd/system/battery-daemon.service"))" >&2; exit 1; }
[ -f "$FS/rw_data/battery/battery_daemon" ] ||
    { echo "FAIL: the legacy daemon was not restored" >&2; exit 1; }
[ ! -e "$FS/app/share/scourge/packages/battery/f" ] ||
    { echo "FAIL: a package file survived the inverse" >&2; exit 1; }
grep -q "patched-advanced-qml" \
    "$FS/app/share/AppHomeScreen/qml_eco3.0/HomeScreen/QHMI_HomeScreenMain_Advanced.qml" ||
    { echo "FAIL: the patched host QML was not restored" >&2; exit 1; }
[ -f "$OWNER_SENTINEL" ] ||
    { echo "FAIL: the inverse removed owner data" >&2; exit 1; }
python3 - "$STATE/state/installed/battery.legacy.json" <<'PY'
import json, sys

receipt = json.load(open(sys.argv[1]))
assert receipt["provenance"] == "legacy-adopted", receipt
assert receipt["legacy_id"] == "battery.legacy", receipt
assert receipt["adoption_backup"], receipt
PY
echo "PASS: the approved inverse restores the legacy install in one plan"

# 8. The restored receipt is a normal adopted receipt again: it goes through the
#    generic removal path (no migration record), with only --approve.
if ! "$PKG" remove battery.legacy --approve --allow-unsigned \
    >"$TMP/legacy.json" 2>"$TMP/legacy.err"; then
    cat "$TMP/legacy.err" >&2
    exit 1
fi
[ ! -e "$STATE/state/installed/battery.legacy.json" ] ||
    { echo "FAIL: the restored receipt was not removed" >&2; exit 1; }
# A generic removal of the adopted receipt restores the bytes it snapshotted; it
# does not retire the legacy install (that is `migrate`'s job).
[ "$(cat "$FS/rw_data/battery/battery_daemon")" = "legacy-daemon" ] ||
    { echo "FAIL: the generic removal did not restore the legacy daemon" >&2; exit 1; }
echo "PASS: the restored legacy receipt still uses the generic removal path"

echo "ALL PASS: migrate CLI"
