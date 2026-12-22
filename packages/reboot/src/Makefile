# SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
# SPDX-License-Identifier: AGPL-3.0-only
CC ?= gcc
CFLAGS ?= -O2 -Wall -Wextra
LDFLAGS ?= -static
all: reboot_daemon
reboot_daemon: reboot_daemon.c
	$(CC) $(CFLAGS) $(LDFLAGS) -o $@ $<
clean:
	rm -f reboot_daemon
.PHONY: all clean
