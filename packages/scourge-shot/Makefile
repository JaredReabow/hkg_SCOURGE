# SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
# SPDX-License-Identifier: AGPL-3.0-only

HERE := $(dir $(abspath $(lastword $(MAKEFILE_LIST))))

.PHONY: all bundle bundle-upgrade verify manifest test

all: verify

verify:
	python3 "$(HERE)scripts/verify_bundle.py" --dir "$(HERE)."

manifest:
	python3 "$(HERE)scripts/verify_bundle.py" --dir "$(HERE)." --write

bundle:
	sh "$(HERE)scripts/build_bundle.sh"

bundle-upgrade:
	@test -n "$(PRIOR)" || { echo "usage: make bundle-upgrade PRIOR=<installed-sha256>" >&2; exit 2; }
	sh "$(HERE)scripts/build_bundle.sh" --prior-sha256 "$(PRIOR)"

test: verify
	bash "$(HERE)tests/test_cli.sh"
	python3 "$(HERE)tests/test_manifest.py"
	python3 "$(HERE)tests/test_shot_put.py"
