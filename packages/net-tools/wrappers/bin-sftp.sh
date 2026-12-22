#!/bin/sh
# SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
# SPDX-License-Identifier: AGPL-3.0-only
# /usr/bin/sftp: the packaged OpenSSH sftp client uses the packaged static
# ssh as its transport, so it never depends on a system /usr/bin/ssh.
exec /app/share/scourge/packages/net-tools/bin/sftp \
    -S /app/share/scourge/packages/net-tools/bin/ssh "$@"
