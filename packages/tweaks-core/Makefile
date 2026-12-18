# SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
# SPDX-License-Identifier: AGPL-3.0-only
.PHONY: all payload test clean

all: payload

payload:
	sh scripts/build_payload.sh

test: payload
	sh tests/test_core.sh
	sh tests/test_dlt.sh
	sh tests/test_restart.sh

clean:
	$(MAKE) -C src clean
	rm -rf out/usb
