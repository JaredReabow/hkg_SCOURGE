# SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
# SPDX-License-Identifier: AGPL-3.0-only
.PHONY: test test-fast bundle

test:
	python3 -m unittest discover -s tests -p 'test_*.py' -v

test-fast:
	python3 -m unittest tests.test_manifest tests.test_qml tests.test_rename -v

bundle:
	sh scripts/build_bundle.sh
