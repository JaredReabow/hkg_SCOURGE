# SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
# SPDX-License-Identifier: AGPL-3.0-only
CC ?= gcc
CFLAGS ?= -O2 -Wall -Wextra
LDFLAGS ?= -static
all: netbridge_daemon
netbridge_daemon: netbridge_daemon.c
	$(CC) $(CFLAGS) $(LDFLAGS) -o $@ $<
clean:
	rm -f netbridge_daemon
.PHONY: all clean
