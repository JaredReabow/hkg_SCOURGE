#!/bin/sh
# SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
# SPDX-License-Identifier: AGPL-3.0-only
# /usr/bin/scp: the installed wifi core owns dropbear, the SSH account and
# the listener. This wrapper only exposes dropbearmulti's built-in scp
# applet, for both the client and the server side of an scp transfer.
exec /rw_data/wifi/bin/dropbearmulti scp "$@"
