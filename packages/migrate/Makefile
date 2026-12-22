# SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
# SPDX-License-Identifier: AGPL-3.0-only
# QUARANTINED historical migration packaging tree: new packaging is disabled;
# build_payload.sh refuses (STOP and preserve state, docs/38 §3.1). Historical
# sources and the clean target remain for audit.
.PHONY: all payload test clean

all: payload

payload:
	sh scripts/build_payload.sh

test: payload
	python3 tests/test_migrate.py

clean:
	rm -rf out/usb
