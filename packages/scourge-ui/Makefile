# SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
# SPDX-License-Identifier: AGPL-3.0-only
.PHONY: payload test test-adapter test-altui clean
payload:
	sh scripts/build_overlay.sh

test: payload
	sh tests/test_patcher.sh
	sh tests/test_qt_runtime.sh
	sh tests/adapter/test_adapter_qml.sh
	sh tests/altui/test_configd.sh
	sh tests/altui/test_altui_qml.sh
	sh tests/altui/test_altui_grid_qml.sh

# Production adapter only: no stock QML, no manager, no car claim.
test-adapter:
	sh tests/adapter/test_adapter_qml.sh

test-altui:
	sh tests/altui/test_configd.sh
	sh tests/altui/test_altui_qml.sh
	sh tests/altui/test_altui_grid_qml.sh

clean:
	rm -rf out
