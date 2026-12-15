#!/bin/sh
# SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
# SPDX-License-Identifier: AGPL-3.0-only
# netpolicy_probe.sh — record the evidence behind the docs/28 claim.
#
# It changes no firewall rule, installs nothing and never touches the car's
# network. Every write it can perform, exhaustively:
#   1. `${TMPDIR:-/tmp}/scourge-netpolicy-ss.txt` — the `ss -lntup` snapshot
#      (skipped with --render-only);
#   2. `$SCOURGE_PROBE_RULESET` — the rendered ruleset, only when that variable
#      is set;
#   3. a `mktemp` file holding the rendered ruleset for `nft -c`, only when
#      `nft` exists and the caller is uid 0; removed immediately after the
#      syntax check;
#   4. one transient `systemd-run` unit (IPAddressAllow probe) when available,
#      which systemd discards on exit.
# Run it on the unit (parked) or in the VM lab and attach the output.
#
#   sh /app/share/scourge/scripts/netpolicy_probe.sh [--render-only]
#
# Informational lines (`systemd-version=`, `nft-version=`) never affect the
# exit status. Only measured checks do.
#
# Exit codes:
#   0 = every measured check passed
#   1 = a measured check failed
#   2 = partial: at least one measured check could not be measured
set -u

RENDER_ONLY=0
case "${1:-}" in
    --render-only) RENDER_ONLY=1 ;;
    -h|--help) sed -n '4,22p' "$0" | sed 's/^# //'; exit 0 ;;
    "") ;;
    *) echo "ERROR: unknown argument: $1" >&2; exit 3 ;;
esac

failed=0
partial=0
# A measured check. Anything that is not PASS or FAIL is not a pass.
measured() {
    printf '%s=%s\n' "$1" "$2"
    case "$2" in
        PASS) ;;
        FAIL) failed=1 ;;
        *) partial=1 ;;
    esac
}
# Context that is not a check: versions, paths, snapshots.
info() {
    printf '%s=%s\n' "$1" "$2"
}

find_bin() {
    for candidate in /app/share/scourge/bin/scourge-pkg \
        third_party/rust/build/manager-host/release/scourge-pkg \
        packages/manager/out/bin/scourge-pkg; do
        [ -x "$candidate" ] && { echo "$candidate"; return 0; }
    done
    return 1
}

if [ "$RENDER_ONLY" -eq 0 ]; then
    echo "== unit"
    if command -v systemctl >/dev/null 2>&1; then
        info systemd-version "$(systemctl --version | head -1 | awk '{print $2}')"
    else
        info systemd-version MISSING
    fi
    if command -v nft >/dev/null 2>&1; then
        info nft-version "$(nft --version 2>/dev/null | awk '{print $2}')"
        measured nft-present PASS
    else
        info nft-version MISSING
        measured nft-present FAIL
    fi

    echo "== ipaddress-property (needs systemd >= 235)"
    if command -v systemd-run >/dev/null 2>&1; then
        out=$(systemd-run --quiet --wait --collect --property=IPAddressAllow=localhost \
            --property=IPAddressDeny=any /bin/true 2>&1)
        rc=$?
        if [ "$rc" -eq 0 ]; then
            measured ipaddress-property PASS
        elif printf '%s' "$out" | grep -qiE 'unknown|not supported|failed to parse'; then
            # An old systemd rejects the property; that is a measured FAIL, and
            # docs/28 then keeps the runtime layer as the only guarantee.
            measured ipaddress-property FAIL
            info detail "$(printf '%s' "$out" | head -1)"
        else
            # A privilege/policy refusal (e.g. no interactive authentication as
            # a non-root user) says nothing about property support.
            measured ipaddress-property UNMEASURED
            info detail "$(printf '%s' "$out" | head -1)"
        fi
    else
        measured ipaddress-property UNMEASURED
    fi
fi

echo "== ruleset"
BIN=$(find_bin) || BIN=""
if [ -n "$BIN" ]; then
    ruleset=$("$BIN" netpolicy --render 2>&1)
    if [ -z "$ruleset" ]; then
        measured ruleset-render FAIL
    else
        measured ruleset-render PASS
        if [ -n "${SCOURGE_PROBE_RULESET:-}" ]; then
            printf '%s\n' "$ruleset" > "$SCOURGE_PROBE_RULESET"
            info ruleset-file "$SCOURGE_PROBE_RULESET"
        fi
        if command -v nft >/dev/null 2>&1 && [ "$(id -u)" -eq 0 ]; then
            tmp=$(mktemp) || exit 3
            printf '%s\n' "$ruleset" > "$tmp"
            if nft -c -f "$tmp" >/dev/null 2>&1; then
                measured ruleset-syntax PASS
            else
                measured ruleset-syntax FAIL
            fi
            rm -f "$tmp"
        else
            # nft -c needs CAP_NET_ADMIN; an unprivileged run cannot measure it.
            measured ruleset-syntax UNMEASURED
        fi
    fi
else
    measured ruleset-render SKIP
fi

if [ "$RENDER_ONLY" -eq 0 ]; then
    echo "== listeners"
    if command -v ss >/dev/null 2>&1; then
        snapshot="${TMPDIR:-/tmp}/scourge-netpolicy-ss.txt"
        ss -lntup > "$snapshot" 2>/dev/null
        info snapshot "$snapshot"
        # The media ports (TCP/UDP 7100-7102) are only acceptable on wlan0's
        # own address; a wildcard bind reaches every interface and is a finding.
        wlan_addrs=$(ip -o -4 addr show dev wlan0 2>/dev/null \
            | awk '{print $4}' | cut -d/ -f1 | tr '\n' ' ')
        if [ -z "$wlan_addrs" ]; then
            media=0
        else
            media=1
        fi
        verdicts=$(ss -lntu 2>/dev/null | awk -v wlan="$wlan_addrs" -v media="$media" '
            BEGIN {
                n = split(wlan, parts, " ")
                for (i = 1; i <= n; i++) if (parts[i] != "") wl[parts[i]] = 1
            }
            NR > 1 {
                proto = $1
                local = $5
                port = local; sub(/.*:/, "", port)
                addr = local; sub(/:[^:]*$/, "", addr); gsub(/[\[\]]/, "", addr)
                if (addr ~ /^127\./ || addr == "::1" || addr == "localhost") next
                if (proto == "tcp" && (port == 22 || port == 7000)) next
                if (proto == "udp" && port == 5353) next
                if ((proto == "tcp" || proto == "udp") \
                        && (port == 7100 || port == 7101 || port == 7102)) {
                    if (addr == "0.0.0.0" || addr == "::" || addr == "*") {
                        print "media-wildcard " proto " " local; next
                    }
                    if (media == 0) { print "media-interface-unverified " proto " " local; next }
                    if (!(addr in wl)) { print "media-interface " proto " " local; next }
                    # ss lists a comm name, not a path: only the manager audit
                    # can prove the executable, so do not claim a pass here.
                    print "media-owner-unverified " proto " " local; next
                }
                print "port " proto " " local
            }')
        hard=$(printf '%s\n' "$verdicts" | grep -v '^media-owner-unverified ' \
            | grep -v '^media-interface-unverified ' | grep -v '^$' || true)
        soft=$(printf '%s\n' "$verdicts" \
            | grep -E '^media-(owner|interface)-unverified ' || true)
        if [ -n "$hard" ]; then
            measured listener-audit FAIL
            printf '%s\n' "$hard" | sed 's/^/offender=/'
        elif [ -n "$soft" ]; then
            # A media listener on wlan0 whose owning executable this shell
            # cannot prove: measured as unverified, never as a pass.
            measured listener-audit UNMEASURED
            printf '%s\n' "$soft" | sed 's/^/unverified=/'
            info media-owner-check "run: $BIN netpolicy --apply (root)"
        else
            measured listener-audit PASS
        fi
    else
        measured listener-audit UNMEASURED
    fi
fi

if [ "$failed" -eq 1 ]; then
    exit 1
fi
if [ "$partial" -eq 1 ]; then
    exit 2
fi
exit 0
