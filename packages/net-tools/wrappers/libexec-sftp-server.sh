#!/bin/sh
# SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
# SPDX-License-Identifier: AGPL-3.0-only
# Dropbear hard-codes /usr/libexec/sftp-server for the "sftp" subsystem. The
# real binary stays under /app so updates never need to replace a rootfs
# binary in place.
exec /app/share/scourge/packages/net-tools/bin/sftp-server "$@"
