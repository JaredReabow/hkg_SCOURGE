# SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
# SPDX-License-Identifier: AGPL-3.0-only
CC ?= gcc
CFLAGS ?= -O2 -Wall -Wextra -Werror
LDFLAGS ?= -static

all: battery_daemon

battery_daemon: battery_daemon.c battery_stats.c battery_stats.h ../../common/power_telemetry_feed.h
	$(CC) $(CFLAGS) -I../../common $(LDFLAGS) -o $@ battery_daemon.c battery_stats.c -lm

clean:
	rm -f battery_daemon

.PHONY: all clean
