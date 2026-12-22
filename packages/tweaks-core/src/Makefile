# SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
# SPDX-License-Identifier: AGPL-3.0-only
CC ?= gcc
CFLAGS ?= -O2 -Wall -Wextra -Wno-unused-parameter -Wno-format-truncation
LDFLAGS ?= -static
BUILD_ID ?= $(shell sha256sum tweaks_core.c | cut -c1-12)
CPPFLAGS += -DTWEAKS_BUILD_ID='"$(BUILD_ID)"'

all: tweaks_core wrandr_wrapper

tweaks_core: tweaks_core.c
	$(CC) $(CPPFLAGS) $(CFLAGS) $(LDFLAGS) -o $@ $<

wrandr_wrapper: wrandr_wrapper.c
	$(CC) $(CFLAGS) $(LDFLAGS) -o $@ $<

persist:
	sh ../scripts/build_target_helper.sh

clean:
	rm -f tweaks_core wrandr_wrapper tweaks_persist

.PHONY: all persist clean
