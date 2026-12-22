#!/bin/sh
# SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
# SPDX-License-Identifier: AGPL-3.0-only
# Validate the generated gate table against the authoritative patch tables.
# TARGET: Ioniq 5 Gen5W_L (Linux), firmware NE_E.EUR.S5W_L.001.001.260128 (EU).
set -eu
ROOT=$(CDPATH= cd -- "$(dirname "$0")/../../.." && pwd)
python3 - "$ROOT" <<'PY'
import importlib.util
import json
import sys
from pathlib import Path

root = Path(sys.argv[1])
sys.path.insert(0, str(root / "tools"))
spec = importlib.util.spec_from_file_location("gen", root / "tools/gen_update_gates.py")
gen = importlib.util.module_from_spec(spec)
spec.loader.exec_module(gen)
table = json.loads((root / "config/update_gates.json").read_text())
expected = gen.build(None)
assert table["firmware"] == expected["firmware"]
assert len(table["binaries"]) == 4
for got, want in zip(table["binaries"], expected["binaries"]):
    for key in ("kind", "label", "path", "size", "stock_sha256", "patched_sha256", "stub_hex", "patches"):
        assert got[key] == want[key], (got["label"], key)
assert table["binary_order"] == expected["binary_order"]
assert table["smack_permissive"]["replacements"] == expected["smack_permissive"]["replacements"]
assert table["smack_permissive"]["flag"] == "/etc/smack_permissive"
print("PASS: update_gates.json matches patch_validators.py and 03b_patch_smack.py")
PY
