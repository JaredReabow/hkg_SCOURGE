# SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
# SPDX-License-Identifier: AGPL-3.0-only
.PHONY: test test-real-registry

test:
	sh tests/test_adapter.sh

# Renders the registry the real manager publishes; skips without the manager
# binaries or Qt 6. Same gate, no car and no OEM QML.
test-real-registry:
	python3 ../../tools/vm/tests/test_adapter_real_registry.py
