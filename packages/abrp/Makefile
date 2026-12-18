# SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
# SPDX-License-Identifier: AGPL-3.0-only
.PHONY: all manifest bundle test clean
all: manifest

manifest:
	python3 scripts/build_manifest.py --write

bundle:
	sh scripts/build_bundle.sh

test: manifest
	python3 tests/test_forwarder.py
	python3 tests/test_feed_integration.py

clean:
	rm -rf out build app/target
