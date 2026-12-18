#!/bin/bash
# SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
# SPDX-License-Identifier: AGPL-3.0-only
# TARGET: Ioniq 5 Gen5W_L, firmware NE_E.EUR.S5W_L.001.001.260128 (EU).
#
# First-party AppLauncher wrapper installed by tweaks-debloat-preload (WIP).
# SCOURGE_DEBLOAT_APPLAUNCHER_WRAPPER
# Keeps the vendor heap setting and library environment, deliberately omits
# the Qt V4 interpreter-forcing variables, and passes the stock boot/display
# argument 3 for the ordered IONIQ 5 schedule. Unlike the alternate research
# branch, this wrapper has no SIGSTOP pause gate: stopping AppLauncher can
# also stop its D-Bus service and strand the boot splash on the car.
# The helper restores the exact stock wrapper on toggle-off/uninstall.
export QV4_MM_MAX_CHUNK_SIZE=16384
export LD_LIBRARY_PATH=/app/lib:/navi/navi/Lib
export LD_PRELOAD=/usr/lib/libEGL.so.1
export XDG_RUNTIME_DIR=/var/run/user/root
export QT_QPA_PLATFORM=wayland

launcher_path="${SCOURGE_APPLAUNCHER_BIN:-/app/bin/AppLauncher}"
config_path="${SCOURGE_APPLAUNCH_CONFIG:-/rw_data/applaunch-config.json}"
nice_prog="${SCOURGE_NICE_BIN:-/usr/bin/nice}"
remain_value="${SCOURGE_REMAIN_LIMIT:-3}"

launcher_args="${SCOURGE_APPLAUNCHER_ARGS:-}"
if [ -z "$launcher_args" ]; then
    if [ -s "$config_path" ]; then
        launcher_args="$remain_value"
    else
        launcher_args=3
    fi
fi

[ -d "${launcher_path%/*}" ] && cd "${launcher_path%/*}" 2>/dev/null || cd /app/bin 2>/dev/null || true
# shellcheck disable=SC2086
"$nice_prog" -n -10 "$launcher_path" $launcher_args &
exit 0
