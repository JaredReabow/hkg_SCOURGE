# SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
# SPDX-License-Identifier: AGPL-3.0-only
.PHONY: payload test clean
payload:
	sh ../manager/scripts/build.sh
	sh scripts/build_payload.sh

test: payload
	sh tests/test_sigfree.sh
	sh tests/test_stage.sh

clean:
	rm -rf out
