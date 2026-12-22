#!/usr/bin/env python3
# SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
# SPDX-License-Identifier: AGPL-3.0-only
"""Offline HTTP/route/DNS tests for netbridge_daemon (no root or network)."""
from __future__ import annotations

import json
import os
import shutil
import socket
import subprocess
import sys
import tempfile
import time
import urllib.error
import urllib.request
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
BIN = ROOT / "src/netbridge_daemon"
TMP = Path(tempfile.mkdtemp(prefix="netbridge-daemon-test."))
procs: list[subprocess.Popen] = []


def cleanup() -> None:
    for proc in procs:
        if proc.poll() is None:
            proc.kill()
            proc.wait()
    shutil.rmtree(TMP, ignore_errors=True)


def free_port() -> int:
    s = socket.socket()
    s.bind(("127.0.0.1", 0))
    port = s.getsockname()[1]
    s.close()
    return port


def write_exec(path: Path, text: str) -> None:
    path.write_text(text)
    path.chmod(0o755)


def make_ip_fake(path: Path, routes: Path, log: Path) -> None:
    script = f"""#!/usr/bin/env python3
import sys
from pathlib import Path
routes = Path({str(routes)!r})
log = Path({str(log)!r})
args = sys.argv[1:]
log.open("a").write(" ".join(args) + "\\n")
if args[:2] == ["route"] and len(args) < 3:
    print(routes.read_text(), end="")
    sys.exit(0)
if args[:2] == ["route", "show"] or args[:2] == ["route", "list"]:
    print(routes.read_text(), end="")
    sys.exit(0)
if len(args) < 2 or args[0] != "route":
    sys.exit(2)
cmd = args[1]
def parse(line):
    p = line.split()
    if not p or p[0] != "default":
        return None
    gw = dev = None; metric = 0
    for i, tok in enumerate(p):
        if tok == "via" and i + 1 < len(p): gw = p[i+1]
        if tok == "dev" and i + 1 < len(p): dev = p[i+1]
        if tok == "metric" and i + 1 < len(p): metric = int(p[i+1])
    return (gw, dev, metric)
lines = routes.read_text().splitlines()
gw = args[args.index("via") + 1] if "via" in args else None
dev = args[args.index("dev") + 1] if "dev" in args else None
metric_given = "metric" in args
metric = int(args[args.index("metric") + 1]) if metric_given else 0
def line(gw, dev, metric):
    s = f"default via {{gw}} dev {{dev}}"
    if metric:
        s += f"  metric {{metric}}"
    return s
if cmd == "add":
    if any(parse(x) == (gw, dev, metric) for x in lines):
        sys.stderr.write("RTNETLINK answers: File exists\\n")
        sys.exit(2)
    lines.append(line(gw, dev, metric))
elif cmd == "replace":
    out = []
    for x in lines:
        parsed = parse(x)
        if parsed is not None and parsed[2] == metric:
            continue
        out.append(x)
    out.append(line(gw, dev, metric))
    lines = out
elif cmd == "del":
    out = []
    for x in lines:
        parsed = parse(x)
        if parsed is not None:
            pgw, pdev, pmetric = parsed
            if (gw is None or pgw == gw) and (dev is None or pdev == dev):
                if metric_given and pmetric != metric:
                    out.append(x)
                    continue
                continue
        out.append(x)
    lines = out
else:
    sys.exit(2)
routes.write_text("\\n".join(lines) + "\\n")
"""
    write_exec(path, script)


def make_ping_fake(path: Path, ok_file: Path) -> None:
    write_exec(path, f"#!/bin/sh\ntest -e {ok_file}\n")


def start(port: int, env: dict[str, str]) -> subprocess.Popen:
    proc = subprocess.Popen(
        [str(BIN), "--port", str(port), "--rw-dir", str(env["rw"]),
         "--ip-command", str(env["ip"]), "--ping-command", str(env["ping"]),
         "--resolv-file", str(env["resolv"]),
         "--resolv-backup", str(env["backup"]),
         "--sys-class-net", str(env["sysnet"]),
         "--mounts-file", str(env["mounts"]),
         "--interval-ms", "150"],
        stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL,
    )
    procs.append(proc)
    for _ in range(50):
        if proc.poll() is not None:
            raise AssertionError(f"daemon exited {proc.returncode}")
        try:
            with urllib.request.urlopen(f"http://127.0.0.1:{port}/health", timeout=1) as r:
                if json.load(r).get("service") == "netbridge":
                    return proc
        except (OSError, ValueError):
            pass
        time.sleep(0.1)
    raise AssertionError("daemon did not start")


def get_status(port: int) -> dict:
    with urllib.request.urlopen(f"http://127.0.0.1:{port}/status", timeout=3) as r:
        return json.load(r)


def wait_status(port: int, predicate, timeout: float = 5.0) -> dict:
    deadline = time.time() + timeout
    last = None
    while time.time() < deadline:
        last = get_status(port)
        if predicate(last):
            return last
        time.sleep(0.1)
    raise AssertionError(f"status condition not met: {last}")


def post(port: int, path: str, headers: dict[str, str] | None = None) -> int:
    req = urllib.request.Request(f"http://127.0.0.1:{port}{path}",
                                 method="POST", headers=headers or {})
    try:
        with urllib.request.urlopen(req, timeout=3) as r:
            return r.status
    except urllib.error.HTTPError as e:
        return e.code


def dangling_resolv_case() -> None:
    """Boot-time /etc/resolv.conf -> missing /tmp/resolv.conf symlink."""
    base = TMP / "dangling"
    rw = base / "rw"
    rw.mkdir(parents=True)
    routes = base / "routes"
    routes.write_text(
        "default via 192.0.2.1 dev rmnet_usb0\n"
        "10.55.0.0/24 dev usb0 proto kernel scope link src 10.55.0.2\n"
    )
    sysnet = base / "sysnet"
    (sysnet / "usb0").mkdir(parents=True)
    (sysnet / "usb0/operstate").write_text("up\n")
    mounts = base / "mounts"
    mounts.write_text("")
    (base / "tmpfs").mkdir()
    target = base / "tmpfs" / "resolv.conf"
    link = base / "resolv.conf"
    link.symlink_to(target)
    backup = base / "resolv.orig"
    ip_log = base / "ip.log"
    ip_fake = base / "ip"
    ping_fake = base / "ping"
    ping_ok = base / "ping-ok"
    ping_ok.write_text("1\n")
    make_ip_fake(ip_fake, routes, ip_log)
    make_ping_fake(ping_fake, ping_ok)
    env = {
        "rw": rw, "ip": ip_fake, "ping": ping_fake,
        "resolv": link, "backup": backup,
        "sysnet": sysnet, "mounts": mounts,
    }
    managed = (
        "# Managed by netbridge (Pi first, public DNS fallbacks)\n"
        "nameserver 10.55.0.1\nnameserver 1.1.1.1\nnameserver 8.8.8.8\n"
    )
    port = free_port()
    proc = start(port, env)
    st = wait_status(port, lambda d: d["dns_managed"] is True)
    assert st["service_mode"] == "pi", st
    assert st["message"] == "Using Pi USB gateway", st
    assert link.is_symlink()
    assert target.read_text() == managed
    assert not backup.exists(), "managed content must not become the original backup"

    # A stale backup containing netbridge-managed text (older build/manual
    # recovery) must be discarded, not restored later.
    backup.write_text(managed)
    time.sleep(0.6)
    assert not backup.exists()

    assert post(port, "/config?enabled=0", {"X-Netbridge-App": "1"}) == 200
    wait_status(port, lambda d: d["service_mode"] == "disabled"
                and d["dns_managed"] is False)
    assert not target.exists(), "disable must remove managed DNS when no original existed"
    assert link.is_symlink()

    assert post(port, "/config?enabled=1", {"X-Netbridge-App": "1"}) == 200
    wait_status(port, lambda d: d["dns_managed"] is True)
    assert target.read_text() == managed
    proc.terminate()
    proc.wait(timeout=5)
    assert not target.exists(), "stop must remove managed DNS when no original existed"


def stale_managed_backup_restore_case() -> None:
    """A stale managed backup must not delete a live non-managed resolv.conf."""
    base = TMP / "stale-backup"
    rw = base / "rw"
    rw.mkdir(parents=True)
    (rw / "config.conf").write_text("enabled=0\n")
    routes = base / "routes"
    routes.write_text(
        "default via 192.0.2.1 dev rmnet_usb0\n"
        "10.55.0.0/24 dev usb0 proto kernel scope link src 10.55.0.2\n"
    )
    sysnet = base / "sysnet"
    (sysnet / "usb0").mkdir(parents=True)
    (sysnet / "usb0/operstate").write_text("up\n")
    mounts = base / "mounts"
    mounts.write_text("")
    target = base / "resolv.conf"
    backup = base / "resolv.orig"
    ip_log = base / "ip.log"
    ip_fake = base / "ip"
    ping_fake = base / "ping"
    ping_ok = base / "ping-ok"
    ping_ok.write_text("1\n")
    make_ip_fake(ip_fake, routes, ip_log)
    make_ping_fake(ping_fake, ping_ok)
    env = {
        "rw": rw, "ip": ip_fake, "ping": ping_fake,
        "resolv": target, "backup": backup,
        "sysnet": sysnet, "mounts": mounts,
    }
    managed = (
        "# Managed by netbridge (Pi first, public DNS fallbacks)\n"
        "nameserver 10.55.0.1\nnameserver 1.1.1.1\nnameserver 8.8.8.8\n"
    )
    live = "# Generated by Connection Manager\nnameserver 203.0.113.53\n"

    target.write_text(live)
    backup.write_text(managed)
    port = free_port()
    proc = start(port, env)
    st = wait_status(port, lambda d: d["enabled"] is False
                     and d["service_mode"] == "disabled")
    assert st["dns_managed"] is False, st
    assert target.read_text() == live, "stale backup must not delete live DNS"
    assert not backup.exists(), "stale managed backup must be discarded"
    proc.terminate()
    proc.wait(timeout=5)

    # With a managed live target, the same stale backup is discarded and our
    # own managed target is still removed on stop/disable.
    target.write_text(managed)
    backup.write_text(managed)
    port = free_port()
    proc = start(port, env)
    wait_status(port, lambda d: d["enabled"] is False
                and d["service_mode"] == "disabled")
    assert not target.exists(), "managed target must be removed"
    assert not backup.exists(), "stale managed backup must be discarded"
    proc.terminate()
    proc.wait(timeout=5)


def unmanaged_backup_conflict_case() -> None:
    """A non-managed backup must not overwrite a newer unmanaged live file."""
    base = TMP / "unmanaged-conflict"
    rw = base / "rw"
    rw.mkdir(parents=True)
    (rw / "config.conf").write_text("enabled=0\n")
    routes = base / "routes"
    routes.write_text(
        "default via 192.0.2.1 dev rmnet_usb0\n"
        "10.55.0.0/24 dev usb0 proto kernel scope link src 10.55.0.2\n"
    )
    sysnet = base / "sysnet"
    (sysnet / "usb0").mkdir(parents=True)
    (sysnet / "usb0/operstate").write_text("up\n")
    mounts = base / "mounts"
    mounts.write_text("")
    target = base / "resolv.conf"
    backup = base / "resolv.orig"
    ip_fake = base / "ip"
    ping_fake = base / "ping"
    ping_ok = base / "ping-ok"
    ping_ok.write_text("1\n")
    make_ip_fake(ip_fake, routes, base / "ip.log")
    make_ping_fake(ping_fake, ping_ok)
    env = {
        "rw": rw, "ip": ip_fake, "ping": ping_fake,
        "resolv": target, "backup": backup,
        "sysnet": sysnet, "mounts": mounts,
    }
    managed = (
        "# Managed by netbridge (Pi first, public DNS fallbacks)\n"
        "nameserver 10.55.0.1\nnameserver 1.1.1.1\nnameserver 8.8.8.8\n"
    )
    original = "# Generated by Connection Manager\nnameserver 203.0.113.53\n"
    live = "# Generated by Connection Manager\nnameserver 198.51.100.77\n"
    target.write_text(live)
    backup.write_text(original)
    port = free_port()
    proc = start(port, env)
    st = wait_status(port, lambda d: d["enabled"] is False
                     and d["service_mode"] == "disabled"
                     and "conflict" in d["message"])
    assert st["dns_managed"] is False, st
    assert target.read_text() == live, "newer unmanaged live file must be preserved"
    assert backup.read_text() == original, "backup must be kept on conflict"

    # Once the live target is ours again, the same backup restores normally.
    target.write_text(managed)
    deadline = time.time() + 5
    while time.time() < deadline:
        if not backup.exists() and target.read_text() == original:
            break
        time.sleep(0.1)
    assert not backup.exists(), "backup must be consumed once the live file is ours"
    assert target.read_text() == original

    proc.terminate()
    proc.wait(timeout=5)
    assert target.read_text() == original, "stop must leave the restored file alone"
    assert not backup.exists()


def symlink_loop_case() -> None:
    """Symlink loops/chains must fail safely instead of replacing a link."""
    base = TMP / "symlink-loop"
    rw = base / "rw"
    rw.mkdir(parents=True)
    routes = base / "routes"
    routes.write_text(
        "default via 192.0.2.1 dev rmnet_usb0\n"
        "10.55.0.0/24 dev usb0 proto kernel scope link src 10.55.0.2\n"
    )
    sysnet = base / "sysnet"
    (sysnet / "usb0").mkdir(parents=True)
    (sysnet / "usb0/operstate").write_text("up\n")
    mounts = base / "mounts"
    mounts.write_text("")
    link_a = base / "link_a"
    link_b = base / "link_b"
    link_a.symlink_to("link_b")
    link_b.symlink_to("link_a")
    link = base / "resolv.conf"
    link.symlink_to("link_a")
    backup = base / "resolv.orig"
    ip_log = base / "ip.log"
    ip_fake = base / "ip"
    ping_fake = base / "ping"
    ping_ok = base / "ping-ok"
    ping_ok.write_text("1\n")
    make_ip_fake(ip_fake, routes, ip_log)
    make_ping_fake(ping_fake, ping_ok)
    env = {
        "rw": rw, "ip": ip_fake, "ping": ping_fake,
        "resolv": link, "backup": backup,
        "sysnet": sysnet, "mounts": mounts,
    }
    port = free_port()
    proc = start(port, env)
    st = wait_status(port, lambda d: d["message"] == "cannot resolve resolv.conf")
    assert st["dns_managed"] is False, st
    assert link.is_symlink() and link_a.is_symlink() and link_b.is_symlink()
    assert not backup.exists(), "failed resolution must not save a backup"
    proc.terminate()
    proc.wait(timeout=5)
    assert link.is_symlink() and link_a.is_symlink() and link_b.is_symlink()

    # A chain longer than the dereference limit ending at an existing regular
    # file fails just as safely (realpath must not bypass the depth limit).
    base2 = TMP / "symlink-chain"
    rw2 = base2 / "rw"
    rw2.mkdir(parents=True)
    sysnet2 = base2 / "sysnet"
    (sysnet2 / "usb0").mkdir(parents=True)
    (sysnet2 / "usb0/operstate").write_text("up\n")
    mounts2 = base2 / "mounts"
    mounts2.write_text("")
    routes2 = base2 / "routes"
    routes2.write_text(
        "default via 192.0.2.1 dev rmnet_usb0\n"
        "10.55.0.0/24 dev usb0 proto kernel scope link src 10.55.0.2\n"
    )
    regular = base2 / "regular.conf"
    regular.write_text("# not managed\nnameserver 203.0.113.53\n")
    for i in range(11):
        target = regular if i == 10 else base2 / f"chain{i + 1}"
        (base2 / f"chain{i}").symlink_to(target)
    head = base2 / "resolv.conf"
    head.symlink_to("chain0")
    backup2 = base2 / "resolv.orig"
    ip2 = base2 / "ip"
    ping2 = base2 / "ping"
    ok2 = base2 / "ping-ok"
    ok2.write_text("1\n")
    make_ip_fake(ip2, routes2, base2 / "ip.log")
    make_ping_fake(ping2, ok2)
    env2 = {
        "rw": rw2, "ip": ip2, "ping": ping2,
        "resolv": head, "backup": backup2,
        "sysnet": sysnet2, "mounts": mounts2,
    }
    port = free_port()
    proc = start(port, env2)
    st = wait_status(port, lambda d: d["message"] == "cannot resolve resolv.conf")
    assert st["dns_managed"] is False, st
    assert head.is_symlink()
    for i in range(11):
        assert (base2 / f"chain{i}").is_symlink()
    assert regular.read_text() == "# not managed\nnameserver 203.0.113.53\n"
    assert not backup2.exists()
    proc.terminate()
    proc.wait(timeout=5)


def restore_failure_preserves_backup_case() -> None:
    """If restoring the backup target fails, keep the backup and report it."""
    base = TMP / "restore-fail"
    rw = base / "rw"
    rw.mkdir(parents=True)
    (rw / "config.conf").write_text("enabled=0\n")
    routes = base / "routes"
    routes.write_text(
        "default via 192.0.2.1 dev rmnet_usb0\n"
        "10.55.0.0/24 dev usb0 proto kernel scope link src 10.55.0.2\n"
    )
    sysnet = base / "sysnet"
    (sysnet / "usb0").mkdir(parents=True)
    (sysnet / "usb0/operstate").write_text("up\n")
    mounts = base / "mounts"
    mounts.write_text("")
    link = base / "resolv.conf"
    link.symlink_to("missingdir/resolv.conf")
    backup = base / "resolv.orig"
    original = "# Generated by Connection Manager\nnameserver 203.0.113.53\n"
    backup.write_text(original)
    ip_fake = base / "ip"
    ping_fake = base / "ping"
    ping_ok = base / "ping-ok"
    ping_ok.write_text("1\n")
    make_ip_fake(ip_fake, routes, base / "ip.log")
    make_ping_fake(ping_fake, ping_ok)
    env = {
        "rw": rw, "ip": ip_fake, "ping": ping_fake,
        "resolv": link, "backup": backup,
        "sysnet": sysnet, "mounts": mounts,
    }
    port = free_port()
    proc = start(port, env)
    st = wait_status(port, lambda d: d["message"] == "cannot restore resolv.conf")
    assert st["enabled"] is False, st
    assert backup.read_text() == original, "backup must survive a failed restore"
    assert link.is_symlink()
    assert not (base / "missingdir").exists()
    proc.terminate()
    proc.wait(timeout=5)
    assert backup.read_text() == original


def main() -> int:
    try:
        port = free_port()
        rw = TMP / "rw"
        rw.mkdir()
        routes = TMP / "routes"
        routes.write_text(
            "default via 192.0.2.1 dev rmnet_usb0\n"
            "10.55.0.0/24 dev usb0 proto kernel scope link src 10.55.0.2\n"
            "150.171.109.100 dev rmnet_usb1 scope link\n"
        )
        sysnet = TMP / "sysnet"
        (sysnet / "usb0").mkdir(parents=True)
        (sysnet / "usb0/operstate").write_text("up\n")
        mounts = TMP / "mounts"
        mounts.write_text(
            "/dev/sda1 /media/usb/1/ABCD texfat rw 0 0\n"
        )
        resolv = TMP / "resolv.conf"
        original = "# Generated by Connection Manager\nnameserver 203.0.113.53\n"
        resolv.write_text(original)
        backup = TMP / "resolv.orig"
        ip_log = TMP / "ip.log"
        ip_fake = TMP / "ip"
        ping_fake = TMP / "ping"
        ping_ok = TMP / "ping-ok"
        ping_ok.write_text("1\n")
        make_ip_fake(ip_fake, routes, ip_log)
        make_ping_fake(ping_fake, ping_ok)
        env = {
            "rw": rw, "ip": ip_fake, "ping": ping_fake,
            "resolv": resolv, "backup": backup,
            "sysnet": sysnet, "mounts": mounts,
        }

        start(port, env)
        st = wait_status(port, lambda d: d["service_mode"] == "pi")
        assert st["enabled"] is True and st["usb_present"] is True, st
        assert st["pi_reachable"] is True and st["pi_route"] is True, st
        assert st["cellular_fallback"] is True, st
        assert st["dns_managed"] is True, st
        assert st["dns_servers"] == ["10.55.0.1", "1.1.1.1", "8.8.8.8"], st
        assert st["usb_storage_mounted"] is True, st
        assert st["usb_storage_source"] == "/dev/sda1", st
        text = routes.read_text()
        assert "default via 10.55.0.1 dev usb0" in text, text
        assert "default via 192.0.2.1 dev rmnet_usb0  metric 400" in text, text
        assert "150.171.109.100 dev rmnet_usb1 scope link" in text, text
        assert resolv.read_text() == (
            "# Managed by netbridge (Pi first, public DNS fallbacks)\n"
            "nameserver 10.55.0.1\nnameserver 1.1.1.1\nnameserver 8.8.8.8\n"
        )
        assert backup.read_text() == original
        assert json.loads((rw / "ports.json").read_text())["http"] == port
        saved = json.loads((rw / "status.json").read_text())
        assert saved["app"] == "netbridge" and saved["backend"] == "pi_netbridge"

        # Mutations require the custom header and reject Origin.
        assert post(port, "/config?enabled=0") == 403
        assert post(port, "/config?enabled=2",
                    {"X-Netbridge-App": "1"}) == 400
        assert post(port, "/config?enabled=0",
                    {"X-Netbridge-App": "1", "Origin": "file://"}) == 403
        assert post(port, "/config?enabled=0",
                    {"X-Netbridge-App": "1", "Origin": "null"}) == 403
        assert (rw / "config.conf").exists() is False

        assert post(port, "/config?enabled=0", {"X-Netbridge-App": "1"}) == 200
        st = wait_status(port, lambda d: d["service_mode"] == "disabled")
        assert st["enabled"] is False, st
        text = routes.read_text()
        assert "default via 192.0.2.1 dev rmnet_usb0\n" in text, text
        assert "metric 400" not in text, text
        assert resolv.read_text() == original
        assert (rw / "config.conf").read_text() == "enabled=0\n"

        # Re-enable and then simulate the Pi becoming unreachable.
        assert post(port, "/config?enabled=1", {"X-Netbridge-App": "1"}) == 200
        wait_status(port, lambda d: d["service_mode"] == "pi")
        ping_ok.unlink()
        st = wait_status(port, lambda d: d["service_mode"] == "cellular")
        assert st["pi_reachable"] is False and st["pi_route"] is False, st
        assert "default via 10.55.0.1" not in routes.read_text()
        assert "default via 192.0.2.1 dev rmnet_usb0\n" in routes.read_text()
        assert resolv.read_text() == original

        ping_ok.write_text("1\n")
        wait_status(port, lambda d: d["service_mode"] == "pi")
        assert "default via 10.55.0.1 dev usb0" in routes.read_text()
        assert resolv.read_text() != original

        # A graceful stop restores the cellular path and DNS.
        procs[0].terminate()
        procs[0].wait(timeout=5)
        assert "default via 10.55.0.1" not in routes.read_text()
        assert "default via 192.0.2.1 dev rmnet_usb0\n" in routes.read_text()
        assert resolv.read_text() == original
        dangling_resolv_case()
        stale_managed_backup_restore_case()
        unmanaged_backup_conflict_case()
        symlink_loop_case()
        restore_failure_preserves_backup_case()
        print("PASS: netbridge daemon route/DNS/HTTP/fallback transitions (+dangling/stale/loop/restore-fail/conflict resolv)")
        return 0
    finally:
        cleanup()


if __name__ == "__main__":
    raise SystemExit(main())
