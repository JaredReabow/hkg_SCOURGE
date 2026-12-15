#!/bin/sh
# SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
# SPDX-License-Identifier: AGPL-3.0-only
# /usr/bin/wget: static GNU wget. Point it at the head unit's CA bundle when
# the caller did not choose a WGETRC of their own.
if [ -z "${WGETRC:-}" ] && [ -f /etc/ssl/certs/ca-certificates.crt ]; then
    WGETRC=/app/share/scourge/packages/net-tools/etc/wgetrc
    export WGETRC
fi
exec /app/share/scourge/packages/net-tools/bin/wget "$@"
