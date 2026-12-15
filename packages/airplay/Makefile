# SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
# SPDX-License-Identifier: AGPL-3.0-only
.PHONY: all rust uxplay helper payload test qml package-qml clean scpkg scpkg-unsigned test-scpkg test-plan-evidence

all: payload

rust:
	sh scripts/build_rust.sh

uxplay:
	sh scripts/build_uxplay.sh

rust-fetch:
	sh scripts/build_rust.sh --fetch

helper:
	sh scripts/build_helper.sh

payload:
	sh scripts/build_payload.sh

test:
	sh tests/test_installer.sh

qml:
	sh tests/test_qml.sh

package-qml:
	sh tests/package_qml/test_package_qml.sh

scpkg:
	python3 scripts/build_scpkg.py

scpkg-unsigned:
	python3 scripts/build_scpkg.py --allow-unsigned

test-scpkg:
	python3 tests/test_scpkg.py

test-plan-evidence:
	python3 tests/test_plan_evidence.py --build-manager

clean:
	rm -rf build out
