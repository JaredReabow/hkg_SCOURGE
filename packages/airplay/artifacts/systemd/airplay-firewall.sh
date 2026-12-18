#!/bin/sh
# SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
# SPDX-License-Identifier: AGPL-3.0-only
#
# Open and close exactly the UxPlay media ports the manifest declares:
# TCP and UDP 7100-7102 on wlan0. The manager's netpolicy is nft-based and
# this image has no nft, so the unit owns the iptables rules for its approved
# grant. The platform's vendor mdnsd owns UDP 5353 and is not touched here.
# Rules are idempotent and removed by ExecStopPost.
set -eu

CHAIN=WL_DYNAMIC_IN

add_rule() {
    iptables -C "$CHAIN" -i wlan0 "$@" 2>/dev/null || \
        iptables -I "$CHAIN" 1 -i wlan0 "$@"
}

del_rule() {
    iptables -D "$CHAIN" -i wlan0 "$@" 2>/dev/null || true
}

apply_ports() {
    action="$1"
    for port in 7100 7101 7102; do
        "$action" -p tcp -m tcp --dport "$port" \
            --tcp-flags SYN,RST,ACK SYN -j ACCEPT
        "$action" -p udp -m udp --dport "$port" -j ACCEPT
    done
}

case "${1:-}" in
    start)
        apply_ports add_rule
        ;;
    stop)
        apply_ports del_rule
        ;;
    *)
        echo "usage: $0 start|stop" >&2
        exit 2
        ;;
esac
