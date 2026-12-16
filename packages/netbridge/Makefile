# SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
# SPDX-License-Identifier: AGPL-3.0-only
.PHONY: all manifest bundle test clean
all: manifest

manifest:
	python3 scripts/build_manifest.py

bundle:
	sh scripts/build_bundle.sh

test: manifest
	python3 tests/test_daemon.py
	python3 tests/test_manifest.py
	python3 tests/test_manager_paths.py
	sh tests/test_page_qml.sh

clean:
	$(MAKE) -C src clean
	rm -rf out
