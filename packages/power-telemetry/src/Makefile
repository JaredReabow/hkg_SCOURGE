# SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
# SPDX-License-Identifier: AGPL-3.0-only
CC ?= gcc
CFLAGS ?= -O2 -Wall -Wextra -Werror
LDFLAGS ?= -static

all: power-telemetryd

power-telemetryd: power_telemetryd.c ../../common/power_telemetry_feed.h
	$(CC) $(CFLAGS) -I../../common $(LDFLAGS) -o $@ power_telemetryd.c -lm

clean:
	rm -f power-telemetryd

.PHONY: all clean
