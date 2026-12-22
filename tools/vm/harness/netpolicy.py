# SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
# SPDX-License-Identifier: AGPL-3.0-only
"""Loopback-only daemon policy helpers (docs/28).

These helpers read listener tables; they never change the network. The tables
below mirror `netpolicy::INVENTORY`, `LAN_GRANTS` and `PLATFORM_EXCEPTIONS` in
`scourge-core`; `test_netpolicy.py` asserts they agree so the copy here cannot
drift into a second, weaker policy.

A media listener is accepted only when it sits on the granted interface's own
address and its owning executable is one of the granted binaries — the same
three-part rule the manager audits.
"""
from __future__ import annotations

import re
import shutil
import subprocess
import tempfile
from dataclasses import dataclass
from pathlib import Path
from typing import Mapping

# (protocol, port) -> pins. AirPlay and its owner-override variant both hold
# tcp/7100 on wlan0; either executable is a legitimate owner.
MEDIA_GRANTS = {
    ("tcp", 7100): {
        "interface": "wlan0",
        "executables": {
            "/app/share/scourge/packages/airplay/bin/airplay-receiver",
            "/app/share/scourge/packages/airplay-owner-override/bin/airplay-receiver",
        },
    },
    ("tcp", 7101): {
        "interface": "wlan0",
        "executables": {
            "/app/share/scourge/packages/airplay/bin/airplay-receiver",
        },
    },
    ("tcp", 7102): {
        "interface": "wlan0",
        "executables": {
            "/app/share/scourge/packages/airplay/bin/airplay-receiver",
        },
    },
    ("udp", 7100): {
        "interface": "wlan0",
        "executables": {
            "/app/share/scourge/packages/airplay/bin/airplay-receiver",
        },
    },
    ("udp", 7101): {
        "interface": "wlan0",
        "executables": {
            "/app/share/scourge/packages/airplay/bin/airplay-receiver",
        },
    },
    ("udp", 7102): {
        "interface": "wlan0",
        "executables": {
            "/app/share/scourge/packages/airplay/bin/airplay-receiver",
        },
    },
}
PLATFORM_EXCEPTIONS = {
    ("tcp", 22): "owner SSH on wlan0/usb0 (wifi payload, USB recovery lane)",
    ("udp", 5353): "stock mDNS responder (CarPlay and AirPlay registration)",
    ("tcp", 7000): "stock CarPlay media listener (vendor-owned, unmodified)",
}
# Ports this platform keeps loopback-only; a non-loopback listener on one of
# these is always a finding, even if a package declared it.
LOOPBACK_ONLY_PORTS = {
    ("tcp", 8091): "tweaks-core control plane",
    ("tcp", 8092): "reboot control plane",
    ("tcp", 8094): "scourged package manager",
    ("tcp", 8095): "scourge-term root terminal",
    ("tcp", 8096): "airplay status/policy API (supervisor/owner)",
    ("tcp", 8097): "Pi Netbridge status/control API",
    ("tcp", 8098): "power telemetry snapshot/status API",
    ("tcp", 8099): "ABRP forwarder status/coverage API",
}

V4_LOOPBACK = re.compile(r"^127\.\d{1,3}\.\d{1,3}\.\d{1,3}$")
V6_LOOPBACK = {"::1", "0:0:0:0:0:0:0:1"}
WILDCARDS = {"0.0.0.0", "*", "::", "[::]", "0:0:0:0:0:0:0:0"}


@dataclass(frozen=True)
class Listener:
    protocol: str
    address: str
    port: int
    process: str = ""
    # Granted executables are matched by path; `ss` alone only carries a comm
    # name, so a listener parsed from live output has no proven owner.
    executable: str = ""

    @property
    def loopback(self) -> bool:
        return is_loopback(self.address)

    def describe(self) -> str:
        return f"{self.protocol} {self.address}:{self.port}"


@dataclass(frozen=True)
class Finding:
    listener: Listener
    reason: str

    def describe(self) -> str:
        return f"{self.listener.describe()} — {self.reason}"


def is_loopback(address: str) -> bool:
    """Loopback means reachable only from this unit.

    `0.0.0.0`, `[::]` and `*` are bind-all wildcards: they are the opposite of
    loopback and are exactly the accident this policy exists to catch.
    """
    value = address.strip().strip("[]")
    if value == "localhost":
        return True
    return bool(V4_LOOPBACK.match(value)) or value in V6_LOOPBACK


def is_wildcard(address: str) -> bool:
    return address.strip() in WILDCARDS or address.strip().strip("[]") in WILDCARDS


def parse_ss(text: str) -> list[Listener]:
    """Parse `ss -lntup` / `ss -lntu` / `ss -lnup` output.

    Only sockets in a listening state are emitted. The local address is the
    fifth whitespace-separated column; the port is everything after its last
    colon, so IPv6 literals such as `[::1]:8094` keep their brackets intact.
    """
    listeners: list[Listener] = []
    for line in text.splitlines():
        fields = line.split()
        if len(fields) < 5:
            continue
        protocol = fields[0].lower()
        if not protocol.startswith(("tcp", "udp")):
            continue
        local = fields[4]
        if ":" not in local:
            continue
        address, _, port = local.rpartition(":")
        if not port.isdigit():
            continue
        process = ""
        if "users:" in line:
            match = re.search(r'users:\(\("([^"]+)"', line)
            if match:
                process = match.group(1)
        listeners.append(Listener(protocol.rstrip("6"), address, int(port), process))
    return listeners


def interface_for(interfaces: Mapping[str, list[str]], address: str) -> str | None:
    """Which configured interface owns this address, if any."""
    for name, addresses in interfaces.items():
        if address.strip("[]") in addresses:
            return name
    return None


def unexpected(
    listeners: list[Listener],
    interfaces: Mapping[str, list[str]] | None = None,
) -> list[Finding]:
    """Non-loopback listeners that the pins do not cover.

    `interfaces` maps interface name -> addresses and is what proves the media
    grant sits on wlan0. Without it (or without an owner) a media listener is
    reported as unverified, never as a pass.
    """
    findings: list[Finding] = []
    for listener in listeners:
        if listener.loopback:
            continue
        key = (listener.protocol, listener.port)
        if key in PLATFORM_EXCEPTIONS:
            continue
        if key in LOOPBACK_ONLY_PORTS:
            findings.append(Finding(
                listener, LOOPBACK_ONLY_PORTS[key] + " must not be reachable off-box"))
            continue
        grant = MEDIA_GRANTS.get(key)
        if grant is None:
            findings.append(Finding(listener, "no approved inventory row"))
            continue
        if is_wildcard(listener.address):
            findings.append(Finding(
                listener,
                f"binds every interface; the grant is pinned to {grant['interface']}"))
            continue
        if interfaces is None:
            findings.append(Finding(listener, "interface unverified (no interface map)"))
            continue
        owner = interface_for(interfaces, listener.address)
        if owner is None:
            findings.append(Finding(
                listener,
                f"address is not assigned to any local interface; the grant is pinned "
                f"to {grant['interface']}"))
            continue
        if owner != grant["interface"]:
            findings.append(Finding(
                listener,
                f"reachable on {owner}, but the grant is pinned to {grant['interface']}"))
            continue
        if not listener.executable:
            findings.append(Finding(
                listener, "owner unverified; cannot prove a granted executable owns it"))
            continue
        if listener.executable not in grant["executables"]:
            findings.append(Finding(
                listener,
                f"owned by {listener.executable}, none of the granted executables"))
            continue
    return findings


def ss_snapshot() -> str | None:
    """Live `ss -lntup` for the current namespace, or None when ss is absent."""
    binary = shutil.which("ss")
    if binary is None:
        return None
    result = subprocess.run([binary, "-lntup"], capture_output=True, text=True,
                            timeout=15, check=False)
    return result.stdout


def nft_syntax_check(ruleset: str) -> tuple[bool, str] | None:
    """Validate a ruleset with `nft -c` inside a throwaway user netns.

    `nft -c` needs CAP_NET_ADMIN for its netlink cache, so the check runs under
    `unshare -rn`. Returns None (skip) when unshare, nft or the privilege are
    unavailable: an unverifiable ruleset is reported as unverified, never as a
    pass.
    """
    nft = shutil.which("nft")
    unshare = shutil.which("unshare")
    if nft is None or unshare is None:
        return None
    with tempfile.NamedTemporaryFile("w", suffix=".nft", delete=False) as handle:
        handle.write(ruleset)
        path = Path(handle.name)
    try:
        result = subprocess.run([unshare, "-rn", nft, "-c", "-f", str(path)],
                                capture_output=True, text=True, timeout=30,
                                check=False)
    except (OSError, subprocess.SubprocessError) as error:  # pragma: no cover
        return (False, f"could not run nft -c: {error}")
    finally:
        path.unlink(missing_ok=True)
    detail = (result.stderr or result.stdout).strip().splitlines()
    return (result.returncode == 0, detail[0] if detail else "")
