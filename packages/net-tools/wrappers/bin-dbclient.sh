#!/bin/sh
# SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
# SPDX-License-Identifier: AGPL-3.0-only
# /usr/bin/dbclient: dropbear's scp applet execs this program for the remote
# side of a transfer. The wifi core stays the owner of the SSH client too.
exec /rw_data/wifi/bin/dropbearmulti dbclient "$@"
