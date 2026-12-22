# SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
# SPDX-License-Identifier: AGPL-3.0-only
.PHONY: all payload manifest test clean
all: payload
payload:
	sh scripts/build_payload.sh
manifest: payload
	python3 scripts/build_manifest.py --write
test:
	sh tests/test_connect.sh
clean:
	rm -rf out
