# SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
# SPDX-License-Identifier: AGPL-3.0-only
.PHONY: all payload manifest bundle test clean
all: manifest
payload:
	sh scripts/build_payload.sh
manifest:
	python3 scripts/build_manifest.py
bundle:
	sh scripts/build_bundle.sh
test:
	python3 scripts/build_manifest.py
	python3 ../../packages/common/test_debloat_plugins.py
clean:
	rm -rf out
