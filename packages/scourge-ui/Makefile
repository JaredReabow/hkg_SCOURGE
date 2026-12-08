# SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
# SPDX-License-Identifier: AGPL-3.0-only
.PHONY: payload test clean
payload:
	sh scripts/build_overlay.sh

test: payload
	sh tests/test_patcher.sh
	sh tests/test_qt_runtime.sh

clean:
	rm -rf out
