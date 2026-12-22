# SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
# SPDX-License-Identifier: AGPL-3.0-only
.PHONY: all payload test clean

all: payload

payload:
	sh scripts/build_payload.sh

test: payload
	sh tests/test_qml.sh
	python3 tests/test_options_hash.py

clean:
	rm -rf out/usb
