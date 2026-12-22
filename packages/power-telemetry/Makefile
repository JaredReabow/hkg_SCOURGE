# SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
# SPDX-License-Identifier: AGPL-3.0-only
.PHONY: all manifest verify-manifest bundle test clean
all: manifest

manifest:
	python3 scripts/build_manifest.py --write

verify-manifest:
	python3 scripts/build_manifest.py

bundle:
	sh scripts/build_bundle.sh

test: verify-manifest
	mkdir -p out
	gcc -O2 -Wall -Wextra -Werror -I../common -o out/test_decode tests/test_decode.c -lm
	./out/test_decode
	python3 tests/test_feed.py

clean:
	$(MAKE) -C src clean
	rm -rf out
